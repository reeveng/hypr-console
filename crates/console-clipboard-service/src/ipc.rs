//! The session socket accepts one bounded JSON or raw PNG request per connection.

use console_core_arithmetic::WithinLimits;
use std::cmp::Ordering;
use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{
  LocalFiles,
  filesystem::{self, FileSystem},
};
use console_core_places::{LocalPlaces, Locations};
pub use console_operating_system::Effect;
use console_operating_system::unix_stream::{self, Connector, Listeners, LocalSocket, connect};

use console_clipboard_client::{
  Capture, MAX_TEXT_BYTES, PNG_TIME, TIMEOUT, decode_request, path,
};
pub(crate) use console_clipboard_client::{MAX_PNG_REQUEST, Reply, Request};

pub trait SessionFiles {
  type Places: Locations;
  type Files: FileSystem;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;
}

pub trait SessionSockets {
  type Sockets: Connector + Listeners;

  fn sockets(&mut self) -> &mut Self::Sockets;
}

pub struct LocalClipboard {
  places: LocalPlaces,
  files: LocalFiles,
  sockets: LocalSocket,
}

impl LocalClipboard {
  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalClipboard {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
      sockets: LocalSocket,
    }
  }
}

impl SessionFiles for LocalClipboard {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

impl SessionSockets for LocalClipboard {
  type Sockets = LocalSocket;

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }
}

const MAX_REQUEST: u32 = {
  let Ok(partial) = WithinLimits(MAX_TEXT_BYTES).multiply(6);
  let Ok(value) = WithinLimits(partial).add(128);
  value
};
pub(crate) const MAX_PASTE: u32 = 48 * 1024;

pub(crate) const PEERS: u64 = 8;
pub(crate) const REQUEST_MEMORY: u64 = 135 * 1024 * 1024;

fn capture_path(places: &mut impl Locations) -> io::Result<PathBuf> {
  let socket = path(places)?;

  Ok(socket.with_file_name("paused"))
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture<Dependency: SessionFiles>() -> impl Effect<Capture, io::Error, Dependency> {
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
pub fn set_capture<Dependency: SessionFiles>(
  capture: Capture,
) -> impl Effect<(), io::Error, Dependency> {
  move |services: &mut Dependency| {
    let flag = capture_path(services.places())?;
    let files = services.files();

    match capture {
      Capture::Paused => create_pause_marker(&flag, files),
      Capture::Recording => remove_pause_marker(&flag, files),
    }
  }
}

fn remove_pause_marker(flag: &Path, files: &mut impl FileSystem) -> io::Result<()> {
  match filesystem::remove_file(flag).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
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
pub fn listen<Dependency: SessionFiles + SessionSockets>()
-> impl Effect<UnixListener, io::Error, Dependency> {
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

fn bind(
  socket: &Path,
  services: &mut (impl SessionFiles + SessionSockets),
) -> io::Result<UnixListener> {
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
  services: &mut (impl SessionFiles + SessionSockets),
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

mod transfer;

pub(crate) use transfer::Peer;
