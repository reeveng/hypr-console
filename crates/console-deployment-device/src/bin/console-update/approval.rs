use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use console_operating_system_waiting::clock::Instant;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::UpdateAuthentication;
use console_operating_system_processes::pipe::{PipeService, TimedReadPipe};
use console_core_time::{Effect, MonotonicClock};
use console_login_session::{
  BorrowedSecret, Request, Rules, authenticate, authenticate_without_secret,
};
use console_login_window::Availability;
use console_login_window::stored_pattern::{self, Hash, Matched, StoredPattern};
use console_operating_system_wall_clock::WallClock;

use super::{
  UpdateError, Validation, desktop_account, optional, recorded_version, release_time,
  undo_target, write,
};

const ENROLLED: &str = "update-pattern";
const ATTEMPT: &str = "update-pattern-attempt";
const WAIT_SECONDS: u64 = 5;

pub(super) struct Order {
  pub(super) action: Action,
  method: UpdateAuthentication,
  credential: CredentialBytes,
}

pub(super) enum Action {
  Install(String),
  Undo(String),
  SystemUpgrade,
}

struct CredentialBytes(Vec<u8>);

impl Drop for CredentialBytes {
  fn drop(&mut self) {
    std::hint::black_box(&mut self.0).fill(0);
  }
}

#[derive(Clone, Copy)]
pub(super) enum Input {
  Pattern,
  Selected,
  SystemUpgrade,
}

pub(super) enum Configuration {
  Allow(UpdateAuthentication),
  Disallow(UpdateAuthentication),
}

const INVALID: &str = "invalid update approval request";

impl Order {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn read<Dependency: PipeService>(
    format: Input,
    input: OwnedFd,
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> impl Effect<Self, UpdateError, Dependency> {
    move |pipes: &mut Dependency| {
      const WAIT_FOR_REQUEST: Duration = Duration::from_secs(5);
      let Ok(now) = clock.now();
      let deadline = now.checked_add(WAIT_FOR_REQUEST).ok_or(INVALID)?;
      let pipe = TimedReadPipe::new(input).run(pipes)?;
      let mut bytes = [0_u8; 768];
      let result = pipe
        .read_until(&mut bytes, deadline, clock)
        .run(pipes)
        .map_err(UpdateError::from)
        .and_then(|bytes_read| {
          let request = std::str::from_utf8(bytes_read).map_err(|_| INVALID)?;
          Self::parse(format, request)
        });
      std::hint::black_box(&mut bytes).fill(0);
      result
    }
  }

  fn parse(format: Input, request: &str) -> Result<Self, UpdateError> {
    let submitted = request.strip_suffix('\n').ok_or(INVALID)?;
    let (requested, credentials) = submitted.split_once('\n').ok_or(INVALID)?;
    let (method, secret) = Self::parse_method(format, credentials)?;
    let action = match (format, requested) {
      (Input::SystemUpgrade, console_device_internal_programs::SYSTEM_UPGRADE_REQUEST) => {
        Action::SystemUpgrade
      }
      (Input::SystemUpgrade, _) => return Err(UpdateError::from(INVALID)),
      (Input::Pattern | Input::Selected, _) => match requested.split_once(':') {
        Some(("undo", _)) => {
          let _slot = undo_target(requested).map_err(|_| INVALID)?;
          Action::Undo(requested.to_owned())
        }
        Some(_) | None => {
          let _version = recorded_version(requested).map_err(|_| INVALID)?;
          Action::Install(requested.to_owned())
        }
      },
    };

    match method {
      UpdateAuthentication::Pattern => validate_pattern(secret)?,
      UpdateAuthentication::Fingerprint => match secret {
        "" => {}
        _ => return Err(UpdateError::from(INVALID)),
      },
      UpdateAuthentication::Password => {
        let valid = match secret.len() {
          1..=511 => !secret.contains(['\0', '\n']),
          _ => false,
        };
        let () = valid.then_some(()).ok_or(INVALID)?;
      }
    }

    Ok(Self {
      action,
      method,
      credential: CredentialBytes(secret.as_bytes().to_vec()),
    })
  }

  fn parse_method(
    format: Input,
    credentials: &str,
  ) -> Result<(UpdateAuthentication, &str), UpdateError> {
    Ok(match format {
      Input::Pattern | Input::SystemUpgrade => (UpdateAuthentication::Pattern, credentials),
      Input::Selected => {
        let (key, secret) = credentials.split_once('\n').ok_or(INVALID)?;
        let Ok(found) = UpdateAuthentication::from_key(key);
        let method = found.ok_or(INVALID)?;
        (method, secret)
      }
    })
  }
}

fn validate_pattern(pattern: &str) -> Result<(), UpdateError> {
  match pattern.len() {
    4..=9 => {}
    _ => return Err(UpdateError::from(INVALID)),
  }

  validate_pattern_continued(pattern)
}

fn validate_pattern_continued(pattern: &str) -> Result<(), UpdateError> {
  let mut seen = 0_u16;

  for dot in pattern.bytes() {
    match dot {
      b'a'..=b'i' => {}
      _ => return Err(UpdateError::from(INVALID)),
    }

    let shift = u32::from(dot.wrapping_sub(b'a'));
    let mark = 1_u16.wrapping_shl(shift);

    match seen & mark {
      0 => seen |= mark,
      _ => return Err(UpdateError::from(INVALID)),
    }
  }

  Ok(())
}

pub(super) enum Enrollment {
  Present,
  Absent,
}

fn marker_path(
  releases: &Path,
  method: UpdateAuthentication,
) -> Result<Option<PathBuf>, console_core_never::Never> {
  Ok(match method {
    UpdateAuthentication::Fingerprint => Some(releases.join("update-fingerprint")),
    UpdateAuthentication::Password => Some(releases.join("update-password")),
    UpdateAuthentication::Pattern => None,
  })
}

pub(super) fn configure(releases: &Path, change: Configuration) -> Result<(), UpdateError> {
  let (method, allowing) = match change {
    Configuration::Allow(method) => (method, Some(())),
    Configuration::Disallow(method) => (method, None),
  };
  configure_with_allowing(releases, method, allowing)
}

fn configure_with_allowing(
  releases: &Path,
  method: UpdateAuthentication,
  allowing: Option<()>,
) -> Result<(), UpdateError> {
  let Ok(configured) = marker_path(releases, method);

  match (configured, allowing) {
    (None, Some(())) => enroll(releases),
    (None, None) => forget(releases),
    (Some(file), Some(())) => {
      let _service = pam_service(method)?;
      write(&file, "enabled")
    }
    (Some(file), None) => remove(&file),
  }
}

pub(super) fn report_approval(releases: &Path) -> Result<(), UpdateError> {
  for method in UpdateAuthentication::ALL {
    let Ok(key) = method.key();

    match available(releases, method) {
      Ok(Availability::Available) => println!("{key}"),
      Ok(Availability::Unavailable) => {}
      Err(fault) => console_core_logging::warn!("cannot check {key} update approval: {fault}"),
    }
  }

  Ok(())
}

fn available(releases: &Path, method: UpdateAuthentication) -> Result<Availability, UpdateError> {
  let Ok(configured) = marker_path(releases, method);
  let path = match configured {
    Some(file) => file,
    None => {
      let enrollment = enrolled(releases)?;
      return Ok(match enrollment {
        Enrollment::Present => Availability::Available,
        Enrollment::Absent => Availability::Unavailable,
      });
    }
  };

  available_with_path(method, &path)
}

fn available_with_path(
  method: UpdateAuthentication,
  path: &PathBuf,
) -> Result<Availability, UpdateError> {
  let enabled = optional(path)?;

  match enabled.as_deref() {
    Some("enabled") => pam_credential_available(method),
    Some(_) | None => Ok(Availability::Unavailable),
  }
}

fn pam_credential_available(method: UpdateAuthentication) -> Result<Availability, UpdateError> {
  let account = prepare_account(method)?;
  let person = account_name(&account)?;

  match method {
    UpdateAuthentication::Fingerprint => {
      let Ok(available) = fingerprint_available(person);

      Ok(available)
    }
    UpdateAuthentication::Password => password_available(person),
    UpdateAuthentication::Pattern => Ok(Availability::Unavailable),
  }
}

fn prepare_account(method: UpdateAuthentication) -> Result<String, UpdateError> {
  let _service = pam_service(method)?;
  let account = desktop_account()?;
  Ok(account)
}

fn fingerprint_available(person: &str) -> Result<Availability, console_core_never::Never> {
  let Ok(now) =
    console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
  let Ok(available) = console_login_window::fingerprint::enrolled_for(person, now)
    .run(&mut console_login_window::fingerprint::LocalBus);

  Ok(available)
}

fn password_available(person: &str) -> Result<Availability, UpdateError> {
  let Ok(mut passwd) = Program::Passwd.command_from(Path::new("/usr/bin"));
  let status = super::LocalUpdates::run(super::output(
    passwd.env("LC_ALL", "C").args(["--status", "--", person]),
  ))?;

  Ok(match status.split_whitespace().nth(1) {
    Some("P" | "PS") => Availability::Available,
    Some(_) | None => Availability::Unavailable,
  })
}

fn pam_service(method: UpdateAuthentication) -> Result<&'static str, UpdateError> {
  let (service, config) = match method {
    UpdateAuthentication::Fingerprint => (
      "console-update-fingerprint",
      "/etc/pam.d/console-update-fingerprint",
    ),
    UpdateAuthentication::Password => (
      "console-update-password",
      "/etc/pam.d/console-update-password",
    ),
    UpdateAuthentication::Pattern => {
      return Err(UpdateError::from("invalid PAM approval method"));
    }
  };
  let attributes = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(Path::new(config)),
  )?;
  let trusted = matches!(
    (
      attributes.is_file(),
      attributes.uid(),
      attributes.mode() & 0o022
    ),
    (true, 0, 0)
  );
  trusted
    .then_some(service)
    .ok_or_else(|| UpdateError::from("update approval requires a root-owned PAM service"))
}

fn account_name(account: &str) -> Result<&str, UpdateError> {
  account
    .split(':')
    .next()
    .reject(|name| name.is_empty())
    .ok_or_else(|| UpdateError::from("the desktop account was not found"))
}

pub(super) fn enrolled(releases: &Path) -> Result<Enrollment, UpdateError> {
  let enrolled = hash(releases)?;

  Ok(
    enrolled
      .as_ref()
      .map_or(Enrollment::Absent, |_| Enrollment::Present),
  )
}

pub(super) fn enroll(releases: &Path) -> Result<(), UpdateError> {
  let stored = enroll_stored()?;
  let hash = match stored {
    StoredPattern::Hash(hash) => hash,
    StoredPattern::Absent => {
      return Err(UpdateError::from(
        "set a login pattern before enrolling it for Console updates",
      ));
    }
  };

  validate(&hash.0)?;
  write(&releases.join(ENROLLED), &hash.0)?;
  println!("The login pattern is enrolled for Console updates.");
  Ok(())
}

fn enroll_stored() -> Result<StoredPattern, UpdateError> {
  let account = desktop_account()?;
  let home = account
    .split(':')
    .nth(5)
    .map(Path::new)
    .reject(|path| !path.is_absolute())
    .ok_or("the desktop account has no home directory")?;

  let stored = console_operating_system_atomic_writes::LocalFiles::run(stored_pattern::stored(home))?;
  Ok(stored)
}

pub(super) fn forget(releases: &Path) -> Result<(), UpdateError> {
  remove(&releases.join(ENROLLED))
}

fn remove(path: &Path) -> Result<(), UpdateError> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(path),
  ) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(UpdateError::from(fault))
      }
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn verify<'request, 'clock, Dependency: WallClock>(
  releases: &'request Path,
  order: &'request Order,
) -> impl Effect<(), UpdateError, &'clock Dependency> {
  move |clock: &mut &'clock Dependency| verify_with(releases, order, *clock)
}

fn verify_with(
  releases: &Path,
  order: &Order,
  clock: &impl WallClock,
) -> Result<(), UpdateError> {
  let secret = std::str::from_utf8(&order.credential.0).map_err(|_| INVALID)?;
  let Ok(marker) = marker_path(releases, order.method);
  let configured = match marker {
    Some(file) => file,
    None => return verify_pattern(releases, secret, clock),
  };
  let enabled = optional(&configured)?;

  match enabled.as_deref() {
    Some("enabled") => {}
    Some(_) | None => {
      return Err(UpdateError::from(
        "that authentication method is not enabled for Console updates",
      ));
    }
  }

  verify_pam(order.method, BorrowedSecret(secret))
}

fn verify_pam(
  method: UpdateAuthentication,
  secret: BorrowedSecret<'_>,
) -> Result<(), UpdateError> {
  let account = desktop_account()?;
  let person = account_name(&account)?;
  let service = pam_service(method)?;
  let request = Request {
    service,
    person,
    rules: Rules::System,
  };
  let verified = match method {
    UpdateAuthentication::Pattern | UpdateAuthentication::Password => {
      console_login_session::LocalPam::run(authenticate(request, secret))
    }
    UpdateAuthentication::Fingerprint => {
      console_login_session::LocalPam::run(authenticate_without_secret(request))
    }
  };

  match verified {
    Ok(_transaction) => Ok(()),
    Err(fault) => {
      console_core_logging::debug!("Console update approval failed: {fault}");
      Err(UpdateError::from(
        "administrator authentication was not accepted",
      ))
    }
  }
}

fn verify_pattern(
  releases: &Path,
  pattern: &str,
  clock: &impl WallClock,
) -> Result<(), UpdateError> {
  let enrolled = hash(releases)?;
  let hash = enrolled.ok_or("no pattern is enrolled for Console updates")?;
  let elapsed = release_time().run(&mut &*clock)?;
  let now = elapsed.as_secs();
  let attempt = releases.join(ATTEMPT);

  let last_attempt = optional(&attempt)?;

  match last_attempt {
    Some(last) => {
      let seconds = last.parse::<u64>()?;

      match ::core::cmp::PartialOrd::partial_cmp(
        &(now),
        &(seconds.within_limits_add(WAIT_SECONDS)),
      ) {
        Some(::core::cmp::Ordering::Less) => {
          return Err(UpdateError::from(
            "wait a few seconds before trying the update pattern again",
          ));
        }
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
      }
    }
    None => {}
  }

  write(&attempt, &now.to_string())?;
  let Ok(matched) = stored_pattern::matches(pattern, &hash);

  verify_pattern_with_matched(matched)
}

fn verify_pattern_with_matched(matched: Matched) -> Result<(), UpdateError> {
  match matched {
    Matched::Yes => Ok(()),
    Matched::No => Err(UpdateError::from("the update pattern did not match")),
  }
}

fn hash(releases: &Path) -> Result<Option<Hash>, UpdateError> {
  let record = optional(&releases.join(ENROLLED))?;
  record
    .map(|hash| {
      validate(&hash)?;
      Ok(Hash(hash))
    })
    .transpose()
}

fn validate(hash: &str) -> Result<(), UpdateError> {
  let parts: Vec<_> = hash.split('$').collect();

  match parts.as_slice() {
    ["", "y", settings, salt, checksum] => {
      let valid = match (settings.len(), salt.len(), checksum.len()) {
        (1..=8, 22, 43) => [settings, salt, checksum].iter().all(|part| {
          part
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'/'))
        }),
        _ => false,
      };

      match Validation::from(valid) {
        Validation::Accepted => return Ok(()),
        Validation::Rejected => {}
      }
    }
    _ => {}
  }

  Err(UpdateError::from(
    "the enrolled update pattern does not contain a supported yescrypt hash",
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn system_upgrades_have_one_target_and_a_separate_approval_entry_point() {
    let valid = "system-upgrade\naidc\n";
    assert!(matches!(
      Order::parse(Input::SystemUpgrade, valid),
      Ok(Order {
        action: Action::SystemUpgrade,
        method: UpdateAuthentication::Pattern,
        ..
      })
    ));
    assert!(matches!(
      Order::parse(Input::Pattern, valid),
      Err(fault) if fault.to_string() == INVALID
    ));
    assert!(matches!(
      Order::parse(Input::Selected, "system-upgrade\npattern\naidc\n"),
      Err(fault) if fault.to_string() == INVALID
    ));

    for request in [
      "console-v0.1.7\naidc\n",
      "system-upgrade --config other\naidc\n",
      "system-upgrade\naaaa\n",
      "system-upgrade\naidc\nextra\n",
    ] {
      assert!(matches!(
        Order::parse(Input::SystemUpgrade, request),
        Err(fault) if fault.to_string() == INVALID
      ));
    }
  }

  #[test]
  fn only_the_release_tag_and_distinct_dots_are_accepted() -> Result<(), super::UpdateError> {
    let _ = Order::parse(Input::Pattern, "console-v0.1.7\naidc\n")?;
    let _ = Order::parse(Input::Pattern, "legion-go-v0.1.2\naidc\n")?;

    for request in [
      "legion-go-v0.1.2\naabca\n",
      "legion-go-v0.1.2\nabcj\n",
      "legion-go-v0.1.2\nabc\n",
      "legion-go-v0.1.2\nabcd\nignored\n",
      "--rollback\nabcd\n",
    ] {
      assert!(
        matches!(Order::parse(Input::Pattern, request), Err(fault) if fault.to_string() == INVALID)
      );
    }

    Ok(())
  }

  #[test]
  fn undo_pattern_approval_names_a_slot_and_revision() {
    let target = format!("undo:release-101-234:{}", "a".repeat(40));
    let order = Order::parse(Input::Pattern, &format!("{target}\naidc\n"));
    assert!(matches!(order, Ok(Order { action: Action::Undo(saved), .. }) if saved == target));
    assert!(
      matches!(Order::parse(Input::Pattern, "undo:release-101-234:wrong\naidc\n"), Err(fault) if fault.to_string() == INVALID)
    );
  }

  #[test]
  fn an_update_request_specifies_one_method_and_a_matching_credential() {
    for (request, method) in [
      (
        "console-v0.1.7\nfingerprint\n\n",
        UpdateAuthentication::Fingerprint,
      ),
      (
        "console-v0.1.7\npassword\nexample\n",
        UpdateAuthentication::Password,
      ),
      (
        "console-v0.1.7\npattern\naidc\n",
        UpdateAuthentication::Pattern,
      ),
    ] {
      assert!(
        matches!(Order::parse(Input::Selected, request), Ok(order) if order.method == method)
      );
    }

    for request in [
      "console-v0.1.7\nfingerprint\nexample\n",
      "console-v0.1.7\npassword\n\n",
      "console-v0.1.7\npassword\nexample\nignored\n",
      "console-v0.1.7\nunknown\nexample\n",
    ] {
      assert!(
        matches!(Order::parse(Input::Selected, request), Err(fault) if fault.to_string() == INVALID)
      );
    }
  }

  #[test]
  fn enrollment_accepts_the_login_windows_hash_format() -> Result<(), UpdateError> {
    let hash = stored_pattern::hashed("abcd")?;
    validate(&hash.0)
  }
}
