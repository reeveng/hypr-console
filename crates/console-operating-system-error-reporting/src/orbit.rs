//! An opted-in host keeps severe reports locally until Orbit acknowledges them.
//! `Outbox::send_pending` keeps each report until the transport acknowledges
//! it. Hosts with a read-only home can queue reports in the runtime directory
//! for this pass to copy.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{
  Effect, Reader, Unwritten, Writer, read_bytes, run_shared, whole_without_overwriting,
};
use console_core_bytes::hex::{self, Case};
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::{LocalPlaces, Locations};
use console_core_randomness::SharedRegistry;
use console_operating_system_wall_clock::{UnixTime, wall_time};
use console_operating_system_wall_clock_local::SystemWallClock;
use core::fmt;
use rustix::fs::{FlockOperation, flock};
use serde_json::json;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::string::{String, ToString};
use std::sync::OnceLock;
use url::Url;

const DSN: &str = "ORBIT_ERROR_DSN";
const SLOTS: u32 = 128;
const MESSAGE_CHARS: u16 = 8_192;

struct OutboxName(String);

impl AsRef<Path> for OutboxName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub struct Destination {
  endpoint: Url,
  key: String,
  namespace: OutboxName,
}

pub trait OrbitServices {
  type Files: FileSystem + Reader + Writer;

  fn files(&mut self) -> &mut Self::Files;

  fn configured_destination(&mut self) -> io::Result<Option<String>>;

  fn prepare_directory(&mut self, directory: &Path) -> io::Result<()>;

  fn try_lock_directory(&mut self, directory: &Path) -> io::Result<Option<File>>;

  fn observation_time(&mut self) -> Result<Option<u64>, Never>;

  fn report_id(&mut self, ids: &SharedRegistry) -> io::Result<[u8; 16]>;
}

pub struct LocalOrbit(LocalFiles);

impl LocalOrbit {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(LocalFiles))
  }
}

enum OrbitReport {}

impl OrbitServices for LocalOrbit {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.0
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "this is the configuration boundary for the Orbit reporting destination"
    )
  )]
  fn configured_destination(&mut self) -> io::Result<Option<String>> {
    match std::env::var(DSN) {
      Ok(value) => Ok(Some(value)),
      Err(std::env::VarError::NotPresent) => Ok(None),
      Err(std::env::VarError::NotUnicode(_)) => invalid_dsn(),
    }
  }

  fn prepare_directory(&mut self, directory: &Path) -> io::Result<()> {
    private_directory(directory)
  }

  fn try_lock_directory(&mut self, directory: &Path) -> io::Result<Option<File>> {
    let lock = LocalFiles::run(console_core_atomic_writes::filesystem::open_read_only(
      directory,
    ))?;

    match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
      Ok(()) => Ok(Some(lock)),
      Err(rustix::io::Errno::WOULDBLOCK) => Ok(None),
      Err(fault) => Err(io::Error::from(fault)),
    }
  }

  fn observation_time(&mut self) -> Result<Option<u64>, Never> {
    let Ok(now) = run_shared(wall_time(), &SystemWallClock);

    Ok(match now {
      UnixTime::SinceEpoch(since) => Some(since.as_secs()),
      UnixTime::BeforeEpoch(_) => None,
    })
  }

  fn report_id(&mut self, ids: &SharedRegistry) -> io::Result<[u8; 16]> {
    let report = ids.identifier::<OrbitReport>()?;
    let Ok(id) = report.bits();
    Ok(id.to_be_bytes())
  }
}

impl Destination {
  #[must_use = "this effect does nothing until it is run"]
  pub fn configured<Dependency: OrbitServices>()
  -> impl Effect<Option<Self>, io::Error, Dependency> {
    |services: &mut Dependency| {
      let configured = services.configured_destination()?;

      match configured.as_deref().map(str::trim) {
        Some("") | None => Ok(None),
        Some(value) => Self::parse(value).map(Some),
      }
    }
  }

  fn parse(dsn: &str) -> io::Result<Self> {
    let parsed = Url::parse(dsn).or_else(|_invalid| invalid_dsn())?;
    let key = parsed.username().to_string();
    let allowed = match (
      parsed.scheme(),
      parsed.has_host(),
      parsed.path().trim_end_matches('/'),
      parsed.password(),
      parsed.query(),
      parsed.fragment(),
      key.as_bytes(),
    ) {
      ("https", true, "/errors/1", None, None, None, public_key @ [_, ..]) => {
        public_key.iter().all(u8::is_ascii_hexdigit)
      }
      _ => false,
    };
    let mut endpoint = match allowed.then_some(parsed) {
      Some(verified) => verified,
      None => return invalid_dsn(),
    };

    endpoint.set_username("").or_else(|()| invalid_dsn())?;
    endpoint.set_path("/errors/api/1/envelope/");
    let Ok(hash) = console_core_checksums::sha256::of(dsn.as_bytes());
    let Ok(namespace) = hex::encode(&hash, Case::Lower);

    Ok(Self {
      endpoint,
      key,
      namespace: OutboxName(namespace),
    })
  }

  pub fn endpoint(&self) -> Result<&str, Never> {
    Ok(self.endpoint.as_str())
  }

  pub fn authorization(&self) -> Result<String, Never> {
    Ok(std::format!(
      "X-Sentry-Auth: Sentry sentry_version=7, sentry_key={}",
      self.key
    ))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn outbox<Dependency: Locations>(&self) -> impl Effect<Option<Outbox>, Never, Dependency> {
    move |places: &mut Dependency| {
      let Ok(state) = Base::State.ours().run(places);
      let Ok(runtime) = console_core_places::application_runtime().run(places);

      Ok(state.map(|state_base| Outbox {
        ids: SharedRegistry::default(),
        state: state_base.join("error-reports").join(&self.namespace),
        runtime:
          runtime.map(|runtime_base| runtime_base.join("error-reports").join(&self.namespace)),
      }))
    }
  }
}

fn invalid_dsn<T>() -> io::Result<T> {
  Err(io::Error::new(
    io::ErrorKind::InvalidInput,
    "ORBIT_ERROR_DSN needs an HTTPS Orbit error DSN",
  ))
}

pub struct Outbox {
  ids: SharedRegistry,
  state: PathBuf,
  runtime: Option<PathBuf>,
}

impl Outbox {
  fn queue(&self, envelope: &[u8], services: &mut impl OrbitServices) -> io::Result<()> {
    match (save(&self.state, envelope, services), &self.runtime) {
      (Ok(()), _) => Ok(()),
      (Err(_state_unavailable), Some(runtime)) => save(runtime, envelope, services),
      (Err(fault), None) => Err(fault),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn send_pending<Dependency: OrbitServices>(
    &self,
    send: impl FnMut(&Path) -> io::Result<()>,
  ) -> impl Effect<(), io::Error, Dependency> {
    move |services: &mut Dependency| self.deliver(send, services)
  }

  fn deliver(
    &self,
    mut send: impl FnMut(&Path) -> io::Result<()>,
    services: &mut impl OrbitServices,
  ) -> io::Result<()> {
    services.prepare_directory(&self.state)?;
    let held = services.try_lock_directory(&self.state)?;
    let _lock = match held {
      Some(lock) => lock,
      None => return Ok(()),
    };

    match &self.runtime {
      Some(runtime) => {
        let Ok(queued) = slots(runtime);

        for report in queued {
          match pending(&report, services.files()) {
            Ok(Some(())) => {}
            Ok(None) => continue,
          }

          let envelope = read_bytes(&report).run(services.files())?;

          match save(&self.state, &envelope, services) {
            Ok(()) => filesystem::remove_file(report).run(services.files())?,
            Err(fault) => match fault.kind().cmp(&io::ErrorKind::StorageFull) {
              ::core::cmp::Ordering::Equal => break,
              ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
            },
          }
        }
      }
      None => {}
    }

    let Ok(queued) = slots(&self.state);
    let mut remaining = 16u32;

    for report in queued {
      match pending(&report, services.files()) {
        Ok(None) => continue,
        Ok(Some(())) => {}
      }

      send(&report)?;
      filesystem::remove_file(report).run(services.files())?;
      remaining = remaining.within_limits_subtract(1);

      match remaining {
        0 => break,
        _ => {}
      }
    }

    Ok(())
  }
}

fn private_directory(directory: &Path) -> io::Result<()> {
  LocalFiles::run(filesystem::create_private_folders(directory))?;
  let metadata = LocalFiles::run(console_core_atomic_writes::filesystem::link_metadata(
    directory,
  ))?;

  let private = match (metadata.is_dir(), metadata.mode() & 0o077) {
    (true, 0) => metadata.uid() == rustix::process::geteuid().as_raw(),
    _ => false,
  };

  private.then_some(()).ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::PermissionDenied,
      "the Orbit report directory must be private to its owner",
    )
  })
}

fn slots(directory: &Path) -> Result<impl Iterator<Item = PathBuf> + '_, Never> {
  Ok((0..SLOTS).map(|slot| directory.join(OutboxName(std::format!("{slot:03}.envelope")))))
}

fn pending(at: &Path, files: &mut impl FileSystem) -> Result<Option<()>, Never> {
  Ok(match filesystem::link_metadata(at).run(files) {
    Ok(metadata) => metadata.is_file().then_some(()),
    Err(_unavailable) => None,
  })
}

fn save(directory: &Path, envelope: &[u8], services: &mut impl OrbitServices) -> io::Result<()> {
  services.prepare_directory(directory)?;
  let Ok(candidates) = slots(directory);

  for slot in candidates {
    match filesystem::link_metadata(&slot).run(services.files()) {
      Ok(_occupied) => continue,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => {}
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
      },
    }

    match whole_without_overwriting(&slot, envelope).run(services.files()) {
      Ok(()) => return Ok(()),
      Err(Unwritten::Moving(at, fault)) => {
        match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
          ::core::cmp::Ordering::Equal => continue,
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
            return Err(io::Error::other(Unwritten::Moving(at, fault)));
          }
        }
      }
      Err(fault) => return Err(io::Error::other(fault)),
    }
  }

  Err(io::Error::new(
    io::ErrorKind::StorageFull,
    "the Orbit report queue is full",
  ))
}

#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "the process-wide reporting configuration is read once and then immutable"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "the host opts in through the configuration boundary and all library diagnostics share that fixed destination"
  )
)]
static OUTBOX: OnceLock<Option<Outbox>> = OnceLock::new();

pub fn keep(
  level: super::ReportLevel,
  module: &str,
  message: fmt::Arguments<'_>,
  warn: impl Fn(fmt::Arguments<'_>) -> Result<(), Never>,
) -> Result<(), Never> {
  let outbox = OUTBOX.get_or_init(|| match LocalOrbit::run(Destination::configured()) {
    Ok(Some(destination)) => {
      let Ok(outbox) = LocalPlaces::run(destination.outbox());

      outbox
    }
    Ok(None) => None,
    Err(fault) => {
      let Ok(()) = warn(format_args!("{fault}"));
      None
    }
  });

  match outbox {
    Some(queue) => {
      let kept = LocalOrbit::run(|services: &mut LocalOrbit| {
        let id = services.report_id(&queue.ids)?;
        let report = envelope(level, module, message, services, id)?;
        queue.queue(report.as_bytes(), services)
      });

      match kept {
        Ok(()) => {}
        Err(fault) => {
          let Ok(()) = warn(format_args!(
            "could not queue an Orbit error report: {fault}"
          ));
        }
      }
    }
    None => {}
  }

  Ok(())
}

fn envelope(
  level: super::ReportLevel,
  module: &str,
  message: fmt::Arguments<'_>,
  services: &mut impl OrbitServices,
  id: [u8; 16],
) -> io::Result<String> {
  let Ok(event_id) = hex::encode(&id, Case::Lower);
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "Iterator::take uses a native count for the fixed report character limit"
    )
  )]
  let formatted: String = message
    .to_string()
    .chars()
    .take(usize::from(MESSAGE_CHARS))
    .collect();
  let level_name = match level {
    super::ReportLevel::Error => "error",
    super::ReportLevel::Fatal => "fatal",
  };
  let Ok(timestamp) = services.observation_time();
  let event = json!({
    "event_id": event_id,
    "platform": "native",
    "logger": module,
    "level": level_name,
    "timestamp": timestamp,
    "message": { "formatted": formatted },
    "extra": { "component": module, "severity": level_name, "occurred_unix_seconds": timestamp },
  });
  let header = json!({ "event_id": event_id });
  let item = json!({ "type": "event" });

  Ok(std::format!("{header}\n{item}\n{event}\n"))
}

#[cfg(test)]
mod tests {
  use super::{Case, hex};

  #[test]
  fn report_ids_keep_leading_zeroes_and_lowercase_hexadecimal() {
    let Ok(id) = hex::encode(&[0x00, 0x1a, 0xc5, 0xff], Case::Lower);

    assert_eq!(id, "001ac5ff");
  }
}
