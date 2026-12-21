//! Explicit focus requests for desktop layers that are passive when idle.

use console_core_atomic_writes::{LocalFiles, filesystem, filesystem::FileSystem};
use console_core_places::{LocalPlaces, Locations};
use console_operating_system_linux::{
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
    effect.run(&mut Self::default())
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

    (!instance.is_empty() && !instance.contains(['/', '\0']))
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

      match at.parent() {
        Some(parent) => filesystem::create_folders(parent).run(files)?,
        None => {}
      }

      let socket = match unix_datagram::bind(&at).run(&mut services.sockets) {
        Ok(socket) => socket,
        Err(bind_fault) => {
          bind_after_stale_socket(&at, bind_fault, files, &mut services.sockets)?
        }
      };
      run_shared(unix_datagram::nonblocking(), &socket)?;

      Ok(socket)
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
    let message = match request {
      Request::Take => 1,
      Request::Release => 0,
    };
    let socket = unix_datagram::unbound().run(&mut services.sockets)?;
    run_shared(unix_datagram::nonblocking(), &socket)?;
    let (places, _) = &mut services.storage;
    let at = self.path(places)?;
    run_shared(unix_datagram::send_to(&[message], at), &socket)?;

    Ok(())
  }
}

fn bind_after_stale_socket(
  at: &Path,
  bind_fault: io::Error,
  files: &mut impl FileSystem,
  sockets: &mut impl Datagrams,
) -> io::Result<UnixDatagram> {
  match bind_fault.kind().cmp(&io::ErrorKind::AddrInUse) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(bind_fault),
  }

  let probe = unix_datagram::unbound().run(sockets)?;
  let probe_fault = match run_shared(unix_datagram::connect(at), &probe) {
    Ok(()) => return Err(bind_fault),
    Err(fault) => fault,
  };

  match probe_fault.kind().cmp(&io::ErrorKind::ConnectionRefused) {
    std::cmp::Ordering::Equal => filesystem::remove_file(at).run(files)?,
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(bind_fault),
  }

  unix_datagram::bind(at).run(sockets)
}

#[must_use = "this effect does nothing until it is run"]
pub fn heard<'socket>() -> impl Effect<Option<Request>, io::Error, &'socket UnixDatagram> {
  |socket: &mut &'socket UnixDatagram| read_requests(socket)
}

fn read_requests(socket: &UnixDatagram) -> io::Result<Option<Request>> {
  let mut message = [0; 2];
  let mut last = None;

  for _ in 0..32 {
    match run_shared(unix_datagram::receive(&mut message), socket) {
      Ok(1) => match message {
        [0, _] => last = Some(Request::Release),
        [1, _] => last = Some(Request::Take),
        _ => {}
      },
      Ok(_) => {}
      Err(error) => {
        let kind = error.kind();
        let drained = (kind == io::ErrorKind::WouldBlock).then_some(());
        let interrupted = (kind == io::ErrorKind::Interrupted).then_some(());

        match (drained, interrupted) {
          (Some(()), _) => break,
          (None, Some(())) => continue,
          (None, None) => return Err(error),
        }
      }
    }
  }

  Ok(last)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_listener_uses_the_last_valid_focus_request() -> io::Result<()> {
    use console_operating_system_linux::unix_datagram::{
      DatagramPair, LocalDatagrams, PairMode, pair,
    };

    let DatagramPair {
      sender: sending,
      receiver: listening,
    } = LocalDatagrams::run(pair(PairMode::NonblockingReceiver))?;
    let empty = run_shared(heard(), &listening)?;
    assert_eq!(empty, None);
    sending.send(&[1])?;
    sending.send(&[0, 0])?;
    let last_valid = run_shared(heard(), &listening)?;
    assert_eq!(last_valid, Some(Request::Take));
    sending.send(&[1])?;
    sending.send(&[0])?;
    let last_request = run_shared(heard(), &listening)?;
    assert_eq!(last_request, Some(Request::Release));

    Ok(())
  }
}
