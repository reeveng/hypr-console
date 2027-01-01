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

use console_core_iteration::{Reject, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{
  whole_with_folders, whole_with_folders_and_permissions,
};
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

enum Packet {
  Drained,
  Invalid,
  Received(Site),
}

impl Packet {
  fn parse(bytes: Option<&[u8]>) -> core::result::Result<Self, Never> {
    Ok(match bytes.map(serde_json::from_slice::<SiteRecord>) {
      Some(Ok(record)) => Self::Received(Site::from(record)),
      Some(Err(_invalid)) => Self::Invalid,
      None => Self::Invalid,
    })
  }
}

impl Sites {
  #[must_use = "this effect does nothing until it is run"]
  pub fn bind<Files: FileSystem, Sockets: unix_datagram::Datagrams>(
    paths: &Paths,
  ) -> impl Effect<Self, Failure, (Files, Sockets)> {
    move |(files, sockets): &mut (Files, Sockets)| {
      let Ok(path) = socket_path(paths);

      Self::remove_socket(&path, files)?;

      let socket = unix_datagram::bind(&path).run(sockets)?;
      run_shared(unix_datagram::nonblocking(), &socket)?;
      Ok(Self {
        socket,
        signals: BTreeMap::new(),
      })
    }
  }

  fn remove_socket(path: &Path, files: &mut impl FileSystem) -> Result<()> {
    match filesystem::remove_file(path).run(files) {
      Ok(()) => Ok(()),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(()),
        Ordering::Less | Ordering::Greater => Err(Failure::from(fault)),
      },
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
      let packet = self.packet(&mut bytes)?;

      match packet {
        Packet::Drained => break,
        Packet::Invalid => {}
        Packet::Received(signal) => {
          let Ok(()) = self.record(signal, at);
        }
      }
    }

    Ok(())
  }

  fn record(&mut self, signal: Site, at: u64) -> core::result::Result<(), Never> {
    match signal.at.abs_diff(at).cmp(&FRESH_SECONDS) {
      Ordering::Less | Ordering::Equal => {
        self.signals.insert(signal.pid, signal);
      }
      Ordering::Greater => {}
    }

    Ok(())
  }

  fn packet(&self, bytes: &mut [u8]) -> Result<Packet> {
    match run_shared(unix_datagram::receive(bytes), &self.socket) {
      Ok(received) => {
        let Ok(size) = index(received);
        let Ok(parsed) = Packet::parse(bytes.get(..size));
        Ok(parsed)
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
        Ordering::Equal => Ok(Packet::Drained),
        Ordering::Less | Ordering::Greater => Err(Box::new(fault)),
      },
    }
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

  parse_domain(text)
}

fn parse_domain(text: &str) -> core::result::Result<Option<String>, Never> {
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

  let domain = normalized.trim_end_matches('.');
  Ok(Some(
    domain
      .strip_prefix("www.")
      .map_or(domain, |short| short)
      .to_owned(),
  ))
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
  let mut current = check;

  for _ in 0..8 {
    let Ok(step) = current.trace();

    match step {
      Step::Halt(ownership) => return Ok(ownership),
      Step::Again(next) => current = next,
    }
  }

  Ok(Ownership::OutsideLineage)
}

impl ProcessLineage {
  fn trace(self) -> core::result::Result<Step<Self, Ownership>, Never> {
    match (self.ancestor, self.ancestor.cmp(&self.window)) {
      (0 | 1, _) => return Ok(Step::Halt(Ownership::OutsideLineage)),
      (_, Ordering::Equal) => return Ok(Step::Halt(Ownership::Matches)),
      (_, Ordering::Less | Ordering::Greater) => {}
    }

    let Ok(parent) = parent_of(self.ancestor);
    Ok(match parent {
      Some(ancestor) => Step::Again(Self { ancestor, ..self }),
      None => Step::Halt(Ownership::OutsideLineage),
    })
  }
}

fn parent_of(process: u32) -> core::result::Result<Option<u32>, Never> {
  let stat = match LocalFiles::run(filesystem::read_text(format!("/proc/{process}/stat"))) {
    Ok(stat) => stat,
    Err(_parent_unavailable) => return Ok(None),
  };
  parent_number(&stat)
}

fn parent_number(stat: &str) -> core::result::Result<Option<u32>, Never> {
  let field = stat
    .rsplit_once(") ")
    .and_then(|(_, fields)| fields.split_whitespace().nth(1));

  Ok(match field.map(str::parse) {
    Some(Ok(pid)) => Some(pid),
    Some(Err(_invalid)) => None,
    None => None,
  })
}

fn relay(
  paths: &Paths,
  parent: u32,
  message: Message,
  sockets: &mut impl unix_datagram::Datagrams,
) -> Result<()> {
  let connected = recorder(paths, sockets)?;
  let socket = match connected {
    Some(socket) => socket,
    None => return Ok(()),
  };
  let window = console_compositor::LocalCompositor::run(focused())?;
  relay_focused(&socket, parent, window, &message)
}

fn recorder(
  paths: &Paths,
  sockets: &mut impl unix_datagram::Datagrams,
) -> Result<Option<UnixDatagram>> {
  let socket = unix_datagram::unbound().run(sockets)?;
  run_shared(unix_datagram::nonblocking(), &socket)?;
  let Ok(path) = socket_path(paths);

  match run_shared(unix_datagram::connect(&path), &socket) {
    Ok(()) => Ok(Some(socket)),
    Err(fault) => unavailable_recorder(fault),
  }
}

fn unavailable_recorder(fault: io::Error) -> Result<Option<UnixDatagram>> {
  match Equality::from(matches!(
    fault.kind(),
    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
  )) {
    Equality::Equal => Ok(None),
    Equality::Unequal => Err(Box::new(fault)),
  }
}

fn relay_focused(
  socket: &UnixDatagram,
  parent: u32,
  focused: Option<Window>,
  message: &Message,
) -> Result<()> {
  let (pid, address) = match focused {
    Some(Window {
      pid: Some(pid),
      address,
      ..
    }) => (pid, address),
    Some(Window { pid: None, .. }) | None => return Ok(()),
  };
  let Ok(ownership) = owns_window(ProcessLineage {
    ancestor: parent,
    window: pid,
  });

  match ownership {
    Ownership::Matches => {}
    Ownership::OutsideLineage => return Ok(()),
  }

  let Ok(domain) = relay_domain(message);
  let Ok(at) = run_shared(now(), &SystemWallClock);
  let signal = Site {
    pid,
    address,
    at,
    domain,
  };

  relay_with_signal(socket, &signal)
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

    forward_messages(fd, paths, parent, sockets)
  }
}

fn forward_messages(
  fd: BorrowedFd<'_>,
  paths: &Paths,
  parent: u32,
  sockets: &mut impl unix_datagram::Datagrams,
) -> Result<()> {
  iterate(sockets, |transport| {
    Ok(match next_message(fd) {
      Ok(Some(message)) => {
        let result = relay(paths, parent, message, transport);
        let Ok(()) = report_relay(result);

        Step::Again(transport)
      }
      Ok(None) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

fn report_relay(result: Result<()>) -> core::result::Result<(), Never> {
  match result {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("Browser companion: {fault}"),
  }

  Ok(())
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

    Ok(match read_part(fd, remaining) {
      Ok(step) => step,
      Err(failure) => Step::Halt(Err(failure)),
    })
  })?
}

fn read_part<'a>(
  fd: BorrowedFd<'_>,
  remaining: &'a mut [u8],
) -> Result<Step<&'a mut [u8], Result<NativeRead>>> {
  match console_operating_system_descriptors::read_available(fd, remaining) {
    Ok(0) => Ok(Step::Halt(Ok(NativeRead::Closed))),
    Ok(count) => {
      let Ok(start) = index(count);
      let rest = remaining
        .get_mut(start..)
        .ok_or("invalid companion read length")?;
      Ok(Step::Again(rest))
    }
    Err(fault) => {
      retry_read(fd, fault)?;
      Ok(Step::Again(remaining))
    }
  }
}

#[derive(Clone, Copy)]
enum BrowserFamily {
  Chromium,
  Gecko,
}

fn manifests(paths: &Paths, name: &str) -> Result<(BrowserFamily, Vec<PathBuf>)> {
  let Ok(config) = xdg(console_device_locations::Base::Configuration, &paths.home);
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
    other => return gecko_manifests(paths, other),
  })
}

fn gecko_manifests(paths: &Paths, name: &str) -> Result<(BrowserFamily, Vec<PathBuf>)> {
  Ok(match name {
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
  let contents = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(&launcher),
  ) {
    Ok(contents) => contents,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => return Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Box::new(fault));
      }
    },
  };

  replace_previous_launcher(paths, installed, source, &launcher, &contents)
}

fn replace_previous_launcher(
  paths: &Paths,
  installed: &Path,
  source: &Path,
  launcher: &Path,
  contents: &[u8],
) -> Result<()> {
  let local = paths.home.join(".local/bin");

  for previous in [
    local.join("habits"),
    local.join(env!("CARGO_BIN_NAME")),
    source.with_file_name("habits"),
  ]
  .into_iter()
  .reject(|previous| previous == installed)
  {
    let script = launcher_script(&previous)?;

    match Equality::from(contents == script.as_bytes()) {
      Equality::Equal => {
        return write_launcher(launcher, installed);
      }
      Equality::Unequal => {}
    }
  }

  Ok(())
}

pub fn setup(paths: &Paths, name: &str) -> Result<()> {
  let (family, manifest_directories) = manifests(paths, name)?;
  let extension = extension_directory(paths, family)?;
  let launcher = install_launcher(paths)?;
  install_companion(family, &launcher, &extension, manifest_directories)?;
  instructions(family, &extension)
}

fn install_companion(
  family: BrowserFamily,
  launcher: &Path,
  extension: &Path,
  directories: Vec<PathBuf>,
) -> Result<()> {
  let (extension_manifest, host_manifest) = companion_manifests(family, launcher)?;
  install_extension(extension, &extension_manifest)?;
  install_hosts(directories, &host_manifest)
}

fn extension_directory(paths: &Paths, family: BrowserFamily) -> Result<PathBuf> {
  let extension = match family {
    BrowserFamily::Gecko => paths.state.join("firefox-extension"),
    BrowserFamily::Chromium => paths.state.join("chromium-extension"),
  };
  LocalFiles::run(filesystem::create_private_folders(&extension))?;
  Ok(extension)
}

fn install_launcher(paths: &Paths) -> Result<PathBuf> {
  let launcher = paths.state.join("native-messaging");
  let current_exe = crate::setup::executable().run(&mut crate::setup::LocalLauncher)?;
  write_launcher(&launcher, &current_exe)?;
  Ok(launcher)
}

fn companion_manifests(
  family: BrowserFamily,
  launcher: &Path,
) -> Result<(serde_json::Value, serde_json::Value)> {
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

  Ok((extension_manifest, host_manifest))
}

fn install_extension(extension: &Path, manifest: &serde_json::Value) -> Result<()> {
  let bytes = serde_json::to_vec_pretty(manifest)?;
  LocalFiles::run(whole_with_folders(&extension.join("manifest.json"), &bytes))?;
  LocalFiles::run(whole_with_folders(
    &extension.join("companion.js"),
    companion::SCRIPT.as_bytes(),
  ))?;
  Ok(())
}

fn install_hosts(directories: Vec<PathBuf>, manifest: &serde_json::Value) -> Result<()> {
  let bytes = serde_json::to_vec_pretty(manifest)?;

  for directory in directories {
    LocalFiles::run(whole_with_folders(
      &directory.join("org.console.habits.json"),
      &bytes,
    ))?;
  }

  Ok(())
}

fn instructions(family: BrowserFamily, extension: &Path) -> Result<()> {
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
  fn a_process_name_can_contain_parentheses_and_spaces() {
    assert_eq!(parent_number("19 (browser) worker) S 15 0 0"), Ok(Some(15)));
    assert_eq!(parent_number("19 (browser) S"), Ok(None));
    assert_eq!(parent_number("19 (browser) S bad"), Ok(None));
  }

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
