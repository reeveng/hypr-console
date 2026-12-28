//! A WebExtension reports a hostname over the browser's native messaging API.
//! The recorder accepts it only for the compositor window owned by that browser.

#[path = "../../../generated/console-browser-scripts/companion.rs"]
mod companion;

use console_core_computer_concepts::Equality;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system::{Effect, run_shared, unix_datagram};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{whole_with_folders, whole_with_folders_and_permissions};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::activity::{Window, focused};
use crate::{Failure, Paths, Result, now, setup::shell_word, stored, xdg};

const HOST: &str = "org.console.habits";
const GECKO_ID: &str = "habits@console.local";
const CHROMIUM_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAzqv6PZMz39KHvYj3+ZwDtR5NU1VpE4IXudo2LKGO6zA7poYMsbuK1e73wash8ah+STPm+NyJGsM2hejlxyFW+bA7b1xdlT1dWRyrTeulEGSaqthMHSzvuhpOgMqNQxuFL0mCWkWbZW7TtF9RDYKDwAQouEWW0apS6pzID/WhNR/IVmaWIhIfK4hq4YEi/fRb8Sf36Zd4FBufzOk7mUMwa62Z0xgOO/a+LrHLmZBB/fTXHUMf+s3cJReSaw4Fm981FCOG0zcO++okro43v5vU6kcOv9WGGR1l9YZVcAX1tzZVYDOYO1EvJIvGD5paIDvkagS+3rbSlvhne3pL/mVcOQIDAQAB";
const CHROMIUM_ID: &str = "dccdhemodoiaklmgogdccnlkneclehfb";
const FRESH_SECONDS: u64 = 40;
const CHECK_INPUT: console_core_time::Duration = console_core_time::Duration::new(1, 0);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
  domain: Option<String>,
}

#[derive(Serialize)]
struct Site {
  pid: u32,
  address: String,
  at: u64,
  domain: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SiteRecord {
  pid: u32,
  address: stored::Text<1024>,
  at: u64,
  domain: Option<stored::Text<1024>>,
}

impl From<SiteRecord> for Site {
  fn from(record: SiteRecord) -> Self {
    Self {
      pid: record.pid,
      address: record.address.0,
      at: record.at,
      domain: record.domain.map(|domain| domain.0),
    }
  }
}

pub struct Sites {
  socket: UnixDatagram,
  signals: BTreeMap<u32, Site>,
}

pub trait InputWait {
  fn readable(&mut self, input: BorrowedFd<'_>) -> io::Result<()>;
}

pub struct LocalInputWait;

impl InputWait for LocalInputWait {
  fn readable(&mut self, input: BorrowedFd<'_>) -> io::Result<()> {
    let mut watched = [WatchSource::from((&input, Conditions::READABLE))];
    wait_sources(&mut watched, Some(&CHECK_INPUT)).map(|_events| ())
  }
}

#[must_use]
fn socket_path(paths: &Paths) -> core::result::Result<PathBuf, Never> {
  Ok(paths.runtime.join("sites.sock"))
}

impl Sites {
  #[must_use = "this effect does nothing until it is run"]
  pub fn bind<Files: FileSystem, Sockets: unix_datagram::Datagrams>(
    paths: &Paths,
  ) -> impl Effect<Self, Failure, (Files, Sockets)> {
    move |(files, sockets): &mut (Files, Sockets)| {
      let Ok(path) = socket_path(paths);

      match filesystem::remove_file(&path).run(files) {
        Ok(()) => {}
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          ::core::cmp::Ordering::Equal => {}
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
            return Err(Failure::from(fault));
          }
        },
      }

      let socket = unix_datagram::bind(&path).run(sockets)?;
      run_shared(unix_datagram::nonblocking(), &socket)?;
      Ok(Self {
        socket,
        signals: BTreeMap::new(),
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait_for_signal<Dependency: InputWait>(
    &mut self,
  ) -> impl Effect<(), Failure, Dependency> {
    move |wait: &mut Dependency| match wait.readable(self.socket.as_fd()) {
      Ok(()) => self.receive(),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
        Ordering::Equal => Ok(()),
        Ordering::Less | Ordering::Greater => Err(Failure::from(fault)),
      },
    }
  }

  fn receive(&mut self) -> Result<()> {
    let Ok(at) = run_shared(now(), &SystemWallClock);
    self
      .signals
      .retain(|_, signal| signal.at.abs_diff(at) <= FRESH_SECONDS);
    let mut bytes = [0; 1024];

    for _ in 0..64 {
      let ::core::result::Result::Ok(received) = ::console_core_number_conversion::fixed_index(
        match run_shared(unix_datagram::receive(&mut bytes), &self.socket) {
          Ok(length) => length,
          Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
            ::core::cmp::Ordering::Equal => break,
            ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
              return Err(Box::new(fault));
            }
          },
        },
      );

      let datagram = match bytes.get(
        ..{
          let Ok(native_position) = ::console_core_number_conversion::index(received);
          native_position
        },
      ) {
        Some(bytes_2) => bytes_2,
        None => continue,
      };
      let signal = match serde_json::from_slice::<SiteRecord>(datagram) {
        Ok(record) => Site::from(record),
        Err(_invalid_signal) => continue,
      };

      match ::core::cmp::PartialOrd::partial_cmp(&(signal.at.abs_diff(at)), &(FRESH_SECONDS)) {
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
          self.signals.insert(signal.pid, signal);
        }
        Some(::core::cmp::Ordering::Greater) | None => {}
      }
    }

    Ok(())
  }

  #[must_use]
  pub fn domain(&self, window: &Window, at: u64) -> core::result::Result<Option<String>, Never> {
    Ok(window.pid.and_then(|pid| {
      let signal = self.signals.get(&pid)?;

      let age = signal.at.abs_diff(at).cmp(&FRESH_SECONDS);

      match (Equality::from(signal.address == window.address), age) {
        (Equality::Equal, Ordering::Less | Ordering::Equal) => signal.domain.clone(),
        (Equality::Unequal, _) | (_, Ordering::Greater) => None,
      }
    }))
  }
}

#[must_use]
fn normalized_domain(text: &str) -> core::result::Result<Option<String>, Never> {
  let whitespace = text.bytes().take(253).find(u8::is_ascii_whitespace);

  match (text.len().cmp(&253), whitespace) {
    (Ordering::Less | Ordering::Equal, None) => {}
    (Ordering::Greater, _) | (_, Some(_)) => return Ok(None),
  }

  let host = match url::Host::parse(text) {
    Ok(host) => host,
    Err(_invalid_host) => return Ok(None),
  };
  let normalized = host.to_string();

  match Equality::from(normalized == text.to_ascii_lowercase()) {
    Equality::Unequal => {
      return Ok(None);
    }
    Equality::Equal => {}
  }

  let normalized_2 = normalized.trim_end_matches('.');
  Ok(Some(match normalized_2.strip_prefix("www.") {
    Some(short) => short.to_owned(),
    None => normalized_2.to_owned(),
  }))
}

struct ProcessLineage {
  ancestor: u32,
  window: u32,
}

enum Ownership {
  Matches,
  OutsideLineage,
}

#[must_use]
fn owns_window(check: ProcessLineage) -> core::result::Result<Ownership, Never> {
  let mut parent = check.ancestor;

  for _ in 0..8 {
    match parent.cmp(&1) {
      Ordering::Less | Ordering::Equal => {
        break;
      }
      Ordering::Greater => {}
    }

    match parent.cmp(&check.window) {
      Ordering::Equal => {
        return Ok(Ownership::Matches);
      }
      Ordering::Less | Ordering::Greater => {}
    }

    let stat = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(format!("/proc/{parent}/stat")),
    ) {
      Ok(stat) => stat,
      Err(_parent_unavailable) => break,
    };

    let fields = {
      let optional_fields = stat.rsplit_once(") ");

      match optional_fields {
        Some((_, matched_fields)) => matched_fields,
        None => break,
      }
    };

    let next = match fields.split_whitespace().nth(1) {
      Some(next) => next,
      None => break,
    };
    parent = match next.parse() {
      Ok(pid_2) => pid_2,
      Err(_invalid_pid) => break,
    };
  }

  Ok(Ownership::OutsideLineage)
}

fn relay(
  paths: &Paths,
  parent: u32,
  message: Message,
  sockets: &mut impl unix_datagram::Datagrams,
) -> Result<()> {
  let socket = unix_datagram::unbound().run(sockets)?;
  run_shared(unix_datagram::nonblocking(), &socket)?;

  let Ok(path) = socket_path(paths);

  match run_shared(unix_datagram::connect(&path), &socket) {
    Ok(()) => {}
    Err(fault) => match Equality::from(matches!(
      fault.kind(),
      io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => return Err(Box::new(fault)),
    },
  }

  let window = {
    let optional_window = console_compositor::LocalCompositor::run(focused())?;

    match optional_window {
      Some(matched_window) => matched_window,
      None => return Ok(()),
    }
  };

  let pid = match window.pid {
    Some(pid) => pid,
    None => return Ok(()),
  };
  let Ok(ownership) = owns_window(ProcessLineage {
    ancestor: parent,
    window: pid,
  });

  match ownership {
    Ownership::Matches => {}
    Ownership::OutsideLineage => return Ok(()),
  }

  let Ok(domain) = relay_domain(&message);
  let Ok(at) = run_shared(now(), &SystemWallClock);
  let signal = Site {
    pid,
    address: window.address,
    at,
    domain,
  };

  relay_with_signal(&socket, &signal)
}

fn relay_domain(message: &Message) -> core::result::Result<Option<String>, Never> {
  Ok(match message.domain.as_deref() {
    Some(text) => {
      let Ok(domain) = normalized_domain(text);
      domain
    }
    None => None,
  })
}

fn relay_with_signal(socket: &UnixDatagram, signal: &Site) -> Result<()> {
  let vec = serde_json::to_vec(signal)?;

  match run_shared(unix_datagram::send(&vec), socket) {
    Ok(()) => Ok(()),
    Err(fault) => match Equality::from(matches!(
      fault.kind(),
      io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionRefused
    )) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(Box::new(fault)),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn host<Input: AsFd, Sockets: unix_datagram::Datagrams>(
  paths: &Paths,
) -> impl Effect<(), Failure, (Input, Sockets)> {
  move |(input, sockets): &mut (Input, Sockets)| {
    let Ok(number) = console_operating_system::processes::parent_number();
    let parent = match number.map(|process| i32::cast_unsigned(process)) {
      Some(present) => present,
      None => 0,
    };
    let fd = input.as_fd();
    console_operating_system_descriptors::nonblocking(fd)?;

    iterate(sockets, |transport| {
      Ok(match next_message(fd) {
        Ok(Some(message)) => {
          match relay(paths, parent, message, transport) {
            Ok(()) => {}
            Err(fault) => console_core_logging::warn!("Browser companion: {fault}"),
          }

          Step::Again(transport)
        }
        Ok(None) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    })?
  }
}

fn next_message(fd: BorrowedFd<'_>) -> Result<Option<Message>> {
  let mut header = [0; 4];
  let length = read_native(fd, &mut header)?;

  match length {
    NativeRead::Complete => {}
    NativeRead::Closed => return Ok(None),
  }

  #[cfg(target_endian = "little")]
  let message_size = u32::from_le_bytes(header);
  #[cfg(target_endian = "big")]
  let message_size = u32::from_be_bytes(header);

  match message_size.cmp(&1024) {
    Ordering::Greater => return Err(Box::from("browser companion sent an oversized message")),
    Ordering::Less | Ordering::Equal => {}
  }

  next_message_with_message_size(fd, message_size)
}

fn next_message_with_message_size(
  fd: BorrowedFd<'_>,
  message_size: u32,
) -> Result<Option<Message>> {
  let Ok(byte_count) = index(message_size);
  let mut storage = [0; 1024];
  let bytes = storage
    .get_mut(..byte_count)
    .ok_or("invalid companion message length")?;
  let body = read_native(fd, bytes)?;

  match body {
    NativeRead::Complete => serde_json::from_slice(bytes).map(Some).map_err(Box::from),
    NativeRead::Closed => Err(Box::from(
      "browser companion message ended before its declared length",
    )),
  }
}

enum NativeRead {
  Complete,
  Closed,
}

fn retry_read(fd: BorrowedFd<'_>, fault: io::Error) -> Result<()> {
  let ready = match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
    Ordering::Equal => LocalInputWait.readable(fd),
    Ordering::Less | Ordering::Greater => Err(fault),
  };

  ready.or_else(
    |failure| match failure.kind().cmp(&io::ErrorKind::Interrupted) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(Box::from(failure)),
    },
  )
}

fn read_native(fd: BorrowedFd<'_>, bytes: &mut [u8]) -> Result<NativeRead> {
  iterate(bytes, |remaining| {
    match remaining {
      [] => return Ok(Step::Halt(Ok(NativeRead::Complete))),
      [_, ..] => {}
    }

    let received =
      console_operating_system_descriptors::read_available(fd, &mut *remaining).map(|length| {
        let Ok(count) = fixed_index(length);
        count
      });

    Ok(match received {
      Ok(0) => Step::Halt(Ok(NativeRead::Closed)),
      Ok(count) => {
        let Ok(offset) = index(count);

        match remaining.get_mut(offset..) {
          Some(rest) => Step::Again(rest),
          None => Step::Halt(Err(Box::from("invalid companion read length"))),
        }
      }
      Err(fault) => match retry_read(fd, fault) {
        Ok(()) => Step::Again(remaining),
        Err(failure) => Step::Halt(Err(failure)),
      },
    })
  })?
}

#[derive(Clone, Copy)]
enum BrowserFamily {
  Chromium,
  Gecko,
}

fn manifests(paths: &Paths, name: &str) -> Result<(BrowserFamily, Vec<PathBuf>)> {
  let Ok(config) = xdg(console_core_places::Base::Configuration, &paths.home);
  Ok(match name {
    "brave" => (
      BrowserFamily::Chromium,
      vec![config.join("BraveSoftware/Brave-Browser/NativeMessagingHosts")],
    ),
    "chromium" => (
      BrowserFamily::Chromium,
      vec![config.join("chromium/NativeMessagingHosts")],
    ),
    "chrome" => (
      BrowserFamily::Chromium,
      vec![config.join("google-chrome/NativeMessagingHosts")],
    ),
    "firefox" | "zen" => (
      BrowserFamily::Gecko,
      vec![paths.home.join(".mozilla/native-messaging-hosts")],
    ),
    "librewolf" => (
      BrowserFamily::Gecko,
      vec![
        paths.home.join(".librewolf/native-messaging-hosts"),
        paths.home.join(".mozilla/native-messaging-hosts"),
      ],
    ),
    _unknown => {
      return Err(Box::from(
        "unknown browser. Choose brave, chromium, chrome, firefox, librewolf, or zen",
      ));
    }
  })
}

fn launcher_script(executable: &Path) -> Result<String> {
  let program = shell_word(executable)?;
  Ok(format!("#!/bin/sh\nexec {program} native-messaging\n"))
}

fn write_launcher(launcher: &Path, executable: &Path) -> Result<()> {
  let wrapper = launcher_script(executable)?;
  LocalFiles::run(whole_with_folders_and_permissions(
    launcher,
    wrapper.as_bytes(),
    fs::Permissions::from_mode(0o700),
  ))?;
  Ok(())
}

pub(crate) fn update_installed_launcher(
  paths: &Paths,
  installed: &Path,
  source: &Path,
) -> Result<()> {
  let launcher = paths.state.join("native-messaging");
  let contents = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(&launcher),
  ) {
    Ok(contents) => contents,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => return Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Box::new(fault));
      }
    },
  };

  let local = paths.home.join(".local/bin");

  for previous in [
    local.join("habits"),
    local.join(env!("CARGO_BIN_NAME")),
    source.with_file_name("habits"),
  ] {
    match Equality::from(previous == installed) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let script = launcher_script(&previous)?;

    match Equality::from(contents == script.as_bytes()) {
      Equality::Equal => {
        return write_launcher(&launcher, installed);
      }
      Equality::Unequal => {}
    }
  }

  Ok(())
}

pub fn setup(paths: &Paths, name: &str) -> Result<()> {
  let (family, manifest_directories) = manifests(paths, name)?;
  let extension = match family {
    BrowserFamily::Gecko => paths.state.join("firefox-extension"),
    BrowserFamily::Chromium => paths.state.join("chromium-extension"),
  };
  LocalFiles::run(filesystem::create_private_folders(&extension))?;
  let launcher = paths.state.join("native-messaging");
  let current_exe = crate::setup::executable().run(&mut crate::setup::LocalLauncher)?;
  write_launcher(&launcher, &current_exe)?;
  let mut extension_manifest = json!({
    "manifest_version": 3,
    "name": "Habits Companion",
    "version": "0.1.0",
    "description": "Report the active tab’s domain locally to Habits.",
    "incognito": "not_allowed",
    "permissions": ["tabs", "nativeMessaging", "alarms"]
  });
  let mut host_manifest =
    json!({"name": HOST, "description": "Habits Companion", "type": "stdio", "path": launcher});

  let extension_settings = extension_manifest
    .as_object_mut()
    .ok_or("invalid extension manifest")?;
  let host_settings = host_manifest
    .as_object_mut()
    .ok_or("invalid host manifest")?;

  match family {
    BrowserFamily::Gecko => {
      extension_settings.insert(
        String::from("background"),
        json!({"scripts": ["companion.js"]}),
      );
      extension_settings.insert(
        String::from("browser_specific_settings"),
        json!({"gecko": {"id": GECKO_ID, "strict_min_version": "128.0"}}),
      );
      host_settings.insert(String::from("allowed_extensions"), json!([GECKO_ID]));
    }
    BrowserFamily::Chromium => {
      extension_settings.insert(
        String::from("background"),
        json!({"service_worker": "companion.js"}),
      );
      extension_settings.insert(
        String::from("key"),
        serde_json::Value::String(String::from(CHROMIUM_KEY)),
      );
      host_settings.insert(
        String::from("allowed_origins"),
        json!([format!("chrome-extension://{CHROMIUM_ID}/")]),
      );
    }
  }

  let extension_manifest_2 = serde_json::to_vec_pretty(&extension_manifest)?;
  LocalFiles::run(whole_with_folders(
    &extension.join("manifest.json"),
    &extension_manifest_2,
  ))?;
  LocalFiles::run(whole_with_folders(
    &extension.join("companion.js"),
    companion::SCRIPT.as_bytes(),
  ))?;

  for directory in manifest_directories {
    let host_manifest_2 = serde_json::to_vec_pretty(&host_manifest)?;
    LocalFiles::run(whole_with_folders(
      &directory.join("org.console.habits.json"),
      &host_manifest_2,
    ))?;
  }

  match family {
    BrowserFamily::Gecko => {
      println!(
        "Load {} using ‘Load Temporary Add-on’ on about:debugging#/runtime/this-firefox.",
        extension.join("manifest.json").display()
      );
    }
    BrowserFamily::Chromium => {
      println!(
        "Enable Developer mode on the browser’s Extensions page, then ‘Load unpacked’ from {}.",
        extension.display()
      );
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn accepts_hosts_and_rejects_urls_and_paths() {
    assert_eq!(
      normalized_domain("WWW.Example.org."),
      Ok(Some(String::from("example.org")))
    );
    assert_eq!(normalized_domain("[::1]"), Ok(Some(String::from("[::1]"))));

    for invalid in [
      "https://example.org",
      "example.org/path",
      "example.org:1234",
      "a@example.org",
      "a b",
    ] {
      assert_eq!(normalized_domain(invalid), Ok(None));
    }
  }
}
