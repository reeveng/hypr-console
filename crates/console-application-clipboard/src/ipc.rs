//! The session socket accepts one bounded JSON or raw PNG request per connection.

use console_core_time::Duration;
use std::cmp::Ordering;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Instant;

use console_core_atomic_writes::{
  LocalFiles,
  filesystem::{self, FileSystem},
};
use console_core_bytes::Bytes;
use console_core_places::{LocalPlaces, Locations};
pub use console_operating_system_linux::Effect;
use console_operating_system_linux::unix_stream::{
  self, Connector, Listeners, LocalSocket, MonotonicClock, SystemMonotonicClock, Within, connect,
};
use serde::{Deserialize, Serialize};

use crate::history::{Capture, MAX_TEXT_BYTES, Preview};

pub trait ClipboardServices {
  type Places: Locations;
  type Files: FileSystem;
  type Sockets: Connector + Listeners;
  type TimeSource: MonotonicClock<Instant = Instant>;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn clock(&self) -> &Self::TimeSource;
}

pub struct LocalClipboard {
  places: LocalPlaces,
  files: LocalFiles,
  sockets: LocalSocket,
  clock: SystemMonotonicClock,
}

impl LocalClipboard {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self::default())
  }
}

impl Default for LocalClipboard {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
      sockets: LocalSocket,
      clock: SystemMonotonicClock,
    }
  }
}

impl ClipboardServices for LocalClipboard {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Sockets = LocalSocket;
  type TimeSource = SystemMonotonicClock;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn clock(&self) -> &Self::TimeSource {
    &self.clock
  }
}

const TIMEOUT: Duration = Duration::from_millis(250);
const PNG_TIME: Duration = Duration::from_secs(2);
const MAX_REQUEST: u32 = MAX_TEXT_BYTES.saturating_mul(6).saturating_add(128);
const MAX_REPLY: u32 = 24 * 1024;
pub(crate) const MAX_PASTE: u32 = 48 * 1024;

pub const MAX_PNG_REQUEST: u32 = 128 * 1024 * 1024;
pub(crate) const PEERS: u64 = 8;
pub(crate) const REQUEST_MEMORY: u64 = 135 * 1024 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Deserialize, Serialize)]
pub enum Request {
  List,
  ReadText,
  Restore(u64),
  CopyText(String),
  #[serde(skip)]
  CopyPng(Bytes),
  Clear,
  Pause(Capture),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub enum Reply {
  List {
    paused: Capture,
    entries: Vec<Preview>,
  },
  #[serde(rename = "Done")]
  Finished,
  Text(String),
  Unavailable,
}

fn path(places: &mut impl Locations) -> io::Result<PathBuf> {
  let Ok(runtime) = console_core_places::runtime().run(places);
  let directory = runtime.ok_or_else(|| io::Error::other("no session runtime directory"))?;

  Ok(directory.join("console-clipboard/history.sock"))
}

fn capture_path(places: &mut impl Locations) -> io::Result<PathBuf> {
  let socket = path(places)?;

  Ok(socket.with_file_name("paused"))
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture<Dependency: ClipboardServices>() -> impl Effect<Capture, io::Error, Dependency> {
  |services: &mut Dependency| {
    let flag = capture_path(services.places())?;

    match filesystem::metadata(flag).run(services.files()) {
      Ok(_marker) => Ok(Capture::Paused),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(Capture::Recording),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_capture<Dependency: ClipboardServices>(
  capture: Capture,
) -> impl Effect<(), io::Error, Dependency> {
  move |services: &mut Dependency| {
    let flag = capture_path(services.places())?;
    let files = services.files();

    match capture {
      Capture::Paused => create_pause_marker(&flag, files),
      Capture::Recording => match filesystem::remove_file(flag).run(files) {
        Ok(()) => Ok(()),
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          Ordering::Equal => Ok(()),
          Ordering::Less | Ordering::Greater => Err(fault),
        },
      },
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  expect(
    explicit040_no_torn_write,
    reason = "exclusive creation publishes an empty marker whose presence is the entire record"
  )
)]
fn create_pause_marker(flag: &Path, files: &mut impl FileSystem) -> io::Result<()> {
  let created = filesystem::open(
    flag,
    OpenOptions::new().write(true).create_new(true).mode(0o600),
  )
  .run(files);

  match created {
    Ok(_marker) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::AlreadyExists) {
      Ordering::Equal => filesystem::metadata(flag).run(files).map(|_marker| ()),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn listen<Dependency: ClipboardServices>() -> impl Effect<UnixListener, io::Error, Dependency>
{
  |services: &mut Dependency| {
    let socket = path(services.places())?;
    let parent = socket
      .parent()
      .ok_or_else(|| io::Error::other("no clipboard socket directory"))?;
    filesystem::create_folders(parent).run(services.files())?;
    let listener = bind(&socket, services)?;
    unix_stream::listener_mode(&listener, unix_stream::Mode::Nonblocking)
      .run(services.sockets())?;

    Ok(listener)
  }
}

fn bind(socket: &Path, services: &mut impl ClipboardServices) -> io::Result<UnixListener> {
  match unix_stream::bind(socket).run(services.sockets()) {
    Ok(listener) => Ok(listener),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::AddrInUse) {
      Ordering::Equal => rebind_stale(socket, fault, services),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn rebind_stale(
  socket: &Path,
  bind_fault: io::Error,
  services: &mut impl ClipboardServices,
) -> io::Result<UnixListener> {
  match connect(socket).run(services.sockets()) {
    Ok(_active) => Err(bind_fault),
    Err(connect_fault) => match connect_fault.kind().cmp(&io::ErrorKind::ConnectionRefused) {
      Ordering::Equal => {
        filesystem::remove_file(socket).run(services.files())?;
        unix_stream::bind(socket).run(services.sockets())
      }
      Ordering::Less | Ordering::Greater => Err(bind_fault),
    },
  }
}

fn read<T: serde::de::DeserializeOwned>(input: impl Read, maximum: u32) -> io::Result<T> {
  let bytes = console_core_bounded_reads::run(input, console_core_bounded_reads::bytes(maximum))?;
  serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn read_png(input: impl Read) -> io::Result<Bytes> {
  let bytes =
    console_core_bounded_reads::run(input, console_core_bounded_reads::payload(MAX_PNG_REQUEST))?;

  png(bytes)
}

fn png(bytes: Bytes) -> io::Result<Bytes> {
  match bytes.strip_prefix(PNG_SIGNATURE) {
    Some(_payload) => Ok(bytes),
    None => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "expected a PNG image",
    )),
  }
}

fn decode_request(bytes: Bytes) -> io::Result<Request> {
  match bytes.as_ref() {
    [0x89, ..] => png(bytes).map(Request::CopyPng),
    _ => serde_json::from_slice(&bytes).map_err(io::Error::other),
  }
}

fn write(stream: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
  let bytes = serde_json::to_vec(message)?;
  stream.write_all(&bytes)
}

fn finish_request(stream: &UnixStream, timed: Within<'_>) -> io::Result<Reply> {
  stream.shutdown(Shutdown::Write)?;
  read(timed, MAX_REPLY)
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask<Dependency: ClipboardServices>(
  request: Request,
) -> impl Effect<Reply, io::Error, Dependency> {
  move |services: &mut Dependency| {
    let socket = path(services.places())?;
    let stream = connect(&socket).run(services.sockets())?;
    let mut timed = Within::new(&stream, TIMEOUT).run(&mut services.clock())?;
    write(&mut timed, &request)?;
    finish_request(&stream, timed)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn copy_png<Dependency: ClipboardServices>(
  input: impl Read,
) -> impl Effect<Reply, io::Error, Dependency> {
  move |services: &mut Dependency| {
    let png = read_png(input)?;
    let socket = path(services.places())?;
    let stream = connect(&socket).run(services.sockets())?;
    let mut timed = Within::new(&stream, PNG_TIME).run(&mut services.clock())?;
    timed.write_all(&png)?;
    finish_request(&stream, timed)
  }
}

mod transfer;

pub(crate) use transfer::Peer;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn png_requests_keep_their_binary_bytes() -> io::Result<()> {
    let sent = b"\x89PNG\r\n\x1a\n\x00\xff";
    let request = decode_request(Bytes::from(sent.to_vec()))?;
    assert!(matches!(
      request,
      Request::CopyPng(bytes) if bytes.as_ref() == sent
    ));
    let invalid = decode_request(Bytes::from(b"\x89unrecognized".to_vec()));
    assert!(matches!(invalid, Err(fault) if fault.kind() == io::ErrorKind::InvalidData));
    let plain_text_request =
      decode_request(Bytes::from(br#"{"CopyText":"still text"}"#.to_vec()))?;
    assert!(matches!(
      plain_text_request,
      Request::CopyText(text) if text == "still text"
    ));

    Ok(())
  }

  #[test]
  fn a_finished_reply_keeps_its_wire_name() -> Result<(), serde_json::Error> {
    let encoded = serde_json::to_string(&Reply::Finished)?;
    let reply = serde_json::from_str(&encoded)?;

    assert_eq!(encoded, r#""Done""#);
    assert!(matches!(reply, Reply::Finished));

    Ok(())
  }

  #[test]
  fn clipboard_privacy_uses_the_existing_boolean_wire_format() -> Result<(), serde_json::Error> {
    let request = serde_json::from_str::<Request>(r#"{"Pause":true}"#)?;
    assert!(matches!(request, Request::Pause(Capture::Paused)));

    let reply = Reply::List {
      paused: Capture::Recording,
      entries: Vec::new(),
    };
    let encoded = serde_json::to_string(&reply)?;
    assert_eq!(encoded, r#"{"List":{"paused":false,"entries":[]}}"#);

    Ok(())
  }

  #[test]
  fn previews_accept_emitted_labels_and_reject_unknown_or_unbounded_input() {
    let valid = format!(r#"{{"id":1,"label":"{}… "}}"#, "é".repeat(95));
    let oversized = format!(r#"{{"id":1,"label":"{}"}}"#, "é".repeat(98));
    assert!(matches!(
      serde_json::from_str::<Preview>(&valid),
      Ok(_label)
    ));
    assert!(matches!(
      serde_json::from_str::<Preview>(&oversized),
      Err(_too_long)
    ));
    let unknown = r#"{"id":1,"label":"a","extra":true}"#;
    assert!(matches!(
      serde_json::from_str::<Preview>(unknown),
      Err(_extra_field)
    ));
  }
}
