//! Explicit focus requests for desktop layers that are passive when idle.

use console_core_atomic_writes::{LocalFiles, filesystem, filesystem::FileSystem};
use console_core_places::{LocalPlaces, Locations};
use console_operating_system::{
  Effect, run_shared,
  unix_datagram::{self, Datagrams, LocalDatagrams},
};
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

use console_core_never::Never;

pub const FLAG: &str = "--focus";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
  Bar,
  Popups,
  ScreenSelection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
  Take,
  Release,
}

pub struct Services<Places, Files, Sockets> {
  pub storage: (Places, Files),
  pub sockets: Sockets,
}

pub type LocalFocus = Services<LocalPlaces, LocalFiles, LocalDatagrams>;

impl Default for LocalFocus {
  fn default() -> Self {
    Self {
      storage: (LocalPlaces, LocalFiles),
      sockets: LocalDatagrams,
    }
  }
}

impl LocalFocus {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

struct SocketName(String);

impl SocketName {
  fn new(layer: Layer, instance: &str) -> io::Result<Self> {
    let prefix = match layer {
      Layer::Bar => "b",
      Layer::Popups => "n",
      Layer::ScreenSelection => "s",
    };

    instance
      .as_bytes()
      .first()
      .is_some_and(|_| !instance.contains(['/', '\0']))
      .then(|| Self(format!("{prefix}-{instance}.sock")))
      .ok_or_else(|| io::Error::other("layer focus requires a compositor session"))
  }
}

impl AsRef<Path> for SocketName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

impl Layer {
  #[must_use]
  pub fn namespace(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Bar => "desktop-bar-focus-panel",
      Self::Popups => "popup-focus-panel",
      Self::ScreenSelection => "console-screen-selection",
    })
  }

  fn path(self, places: &mut impl Locations) -> io::Result<PathBuf> {
    let Ok(runtime) = console_core_places::application_runtime().run(places);
    let Ok(instance) = console_compositor::instance().run(places);
    let signature = instance
      .as_deref()
      .ok_or_else(|| io::Error::other("layer focus requires a compositor session"))?;
    let name = SocketName::new(self, signature)?;
    let directory = runtime.ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is unset"))?;

    Ok(directory.join(name))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn listen<Places: Locations, Files: FileSystem, Sockets: Datagrams>(
    self,
  ) -> impl Effect<UnixDatagram, io::Error, Services<Places, Files, Sockets>> {
    move |services: &mut Services<Places, Files, Sockets>| {
      let (places, files) = &mut services.storage;
      let at = self.path(places)?;
      prepare_directory(&at, files)?;

      open_listener(&at, files, &mut services.sockets)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn take<Places: Locations, Files, Sockets: Datagrams>(
    self,
  ) -> impl Effect<(), io::Error, Services<Places, Files, Sockets>> {
    move |services: &mut Services<Places, Files, Sockets>| self.send(Request::Take, services)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn release_peer<Places: Locations, Files, Sockets: Datagrams>(
    self,
  ) -> impl Effect<(), io::Error, Services<Places, Files, Sockets>> {
    move |services: &mut Services<Places, Files, Sockets>| {
      let other = match self {
        Self::Bar => Self::Popups,
        Self::Popups => Self::Bar,
        Self::ScreenSelection => return Ok(()),
      };

      other.send(Request::Release, services)
    }
  }

  fn send<Places: Locations, Files, Sockets: Datagrams>(
    self,
    request: Request,
    services: &mut Services<Places, Files, Sockets>,
  ) -> io::Result<()> {
    let Ok(message) = code(request);
    let socket = unix_datagram::unbound().run(&mut services.sockets)?;

    deliver(self, &socket, message, services)
  }
}

fn code(request: Request) -> Result<u8, Never> {
  Ok(match request {
    Request::Take => 1,
    Request::Release => 0,
  })
}

fn deliver<Places: Locations, Files, Sockets: Datagrams>(
  layer: Layer,
  socket: &UnixDatagram,
  message: u8,
  services: &mut Services<Places, Files, Sockets>,
) -> io::Result<()> {
  run_shared(unix_datagram::nonblocking(), socket)?;
  let (places, _) = &mut services.storage;
  let at = layer.path(places)?;
  run_shared(unix_datagram::send_to(&[message], at), socket)?;

  Ok(())
}

fn prepare_directory(at: &Path, files: &mut impl FileSystem) -> io::Result<()> {
  match at.parent() {
    Some(parent) => {
      filesystem::create_folders(parent).run(files)?;

      Ok(())
    }
    None => Ok(()),
  }
}

fn open_listener(
  at: &Path,
  files: &mut impl FileSystem,
  sockets: &mut impl Datagrams,
) -> io::Result<UnixDatagram> {
  let socket = match unix_datagram::bind(at).run(sockets) {
    Ok(socket) => socket,
    Err(bind_fault) => bind_after_stale_socket(at, bind_fault, files, sockets)?,
  };
  run_shared(unix_datagram::nonblocking(), &socket)?;

  Ok(socket)
}

fn when_in_use(fault: io::Error) -> Result<io::Error, io::Error> {
  match fault.kind().cmp(&io::ErrorKind::AddrInUse) {
    std::cmp::Ordering::Equal => Ok(fault),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
  }
}

fn probe_socket(at: &Path, sockets: &mut impl Datagrams) -> io::Result<io::Result<()>> {
  let probe = unix_datagram::unbound().run(sockets)?;

  Ok(run_shared(unix_datagram::connect(at), &probe))
}

fn replace_refused(
  at: &Path,
  bind_fault: io::Error,
  files: &mut impl FileSystem,
  probe: io::Result<()>,
) -> io::Result<()> {
  let probe_fault = match probe {
    Ok(()) => return Err(bind_fault),
    Err(fault) => fault,
  };

  match probe_fault.kind().cmp(&io::ErrorKind::ConnectionRefused) {
    std::cmp::Ordering::Equal => {
      filesystem::remove_file(at).run(files)?;

      Ok(())
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(bind_fault),
  }
}

fn bind_after_stale_socket(
  at: &Path,
  bind_fault: io::Error,
  files: &mut impl FileSystem,
  sockets: &mut impl Datagrams,
) -> io::Result<UnixDatagram> {
  let bind_fault_2 = when_in_use(bind_fault)?;
  let probe = probe_socket(at, sockets)?;
  replace_refused(at, bind_fault_2, files, probe)?;

  unix_datagram::bind(at).run(sockets)
}

#[must_use = "this effect does nothing until it is run"]
pub fn heard<'socket>() -> impl Effect<Option<Request>, io::Error, &'socket UnixDatagram> {
  |socket: &mut &'socket UnixDatagram| read_requests(socket)
}

fn remember(message: [u8; 2], last: &mut Option<Request>) -> Result<(), Never> {
  Ok(match message {
    [0, _] => *last = Some(Request::Release),
    [1, _] => *last = Some(Request::Take),
    _ => {}
  })
}

enum Arrival {
  Again,
  Stop,
}

fn arrival_error(error: io::Error) -> io::Result<Arrival> {
  let kind = error.kind();
  let drained = (kind == io::ErrorKind::WouldBlock).then_some(());
  let interrupted = (kind == io::ErrorKind::Interrupted).then_some(());

  match (drained, interrupted) {
    (Some(()), _) => Ok(Arrival::Stop),
    (None, Some(())) => Ok(Arrival::Again),
    (None, None) => Err(error),
  }
}

fn one_request(
  socket: &UnixDatagram,
  message: &mut [u8; 2],
  last: &mut Option<Request>,
) -> io::Result<Arrival> {
  match run_shared(unix_datagram::receive(message), socket) {
    Ok(1) => {
      let Ok(()) = remember(*message, last);

      Ok(Arrival::Again)
    }
    Ok(_) => Ok(Arrival::Again),
    Err(error) => arrival_error(error),
  }
}

fn read_requests(socket: &UnixDatagram) -> io::Result<Option<Request>> {
  let mut message = [0; 2];
  let mut last = None;

  for _ in 0..32 {
    let arrival = one_request(socket, &mut message, &mut last)?;

    match arrival {
      Arrival::Again => {}
      Arrival::Stop => break,
    }
  }

  Ok(last)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system::unix_datagram::{DatagramPair, LocalDatagrams, PairMode, pair};
  use std::os::unix::net::UnixDatagram;

  fn opened() -> io::Result<DatagramPair> {
    LocalDatagrams::run(pair(PairMode::NonblockingReceiver))
  }

  fn after_padded_release(
    sending: &UnixDatagram,
    listening: &UnixDatagram,
  ) -> io::Result<Option<Request>> {
    sending.send(&[1])?;
    sending.send(&[0, 0])?;

    run_shared(heard(), listening)
  }

  fn after_release(
    sending: &UnixDatagram,
    listening: &UnixDatagram,
  ) -> io::Result<Option<Request>> {
    sending.send(&[1])?;
    sending.send(&[0])?;

    run_shared(heard(), listening)
  }

  #[test]
  fn the_listener_uses_the_last_valid_focus_request() -> io::Result<()> {
    let DatagramPair {
      sender: sending,
      receiver: listening,
    } = opened()?;
    let empty = run_shared(heard(), &listening)?;
    assert_eq!(empty, None);
    let last_valid = after_padded_release(&sending, &listening)?;
    assert_eq!(last_valid, Some(Request::Take));
    let last_request = after_release(&sending, &listening)?;
    assert_eq!(last_request, Some(Request::Release));

    Ok(())
  }
}
