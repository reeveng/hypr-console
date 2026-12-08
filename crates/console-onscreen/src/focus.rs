//! Explicit focus requests for desktop layers that are passive when idle.

use console_core_places::LocalPlaces;
use console_operating_system_linux::{
  run_shared,
  unix_datagram::{self, LocalDatagrams},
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

  fn path(self) -> io::Result<PathBuf> {
    let Ok(runtime) = LocalPlaces::run(console_core_places::application_runtime());
    let Ok(instance) = console_core_places::LocalPlaces::run(console_compositor::instance());
    let signature = instance
      .as_deref()
      .ok_or_else(|| io::Error::other("layer focus requires a compositor session"))?;
    let name = SocketName::new(self, signature)?;
    let directory = runtime.ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is unset"))?;

    Ok(directory.join(name))
  }

  pub fn listen(self) -> io::Result<UnixDatagram> {
    let at = self.path()?;

    match at.parent() {
      Some(parent) => {
        console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::create_folders(parent),
        )?;
      }
      None => {}
    }

    let socket = match LocalDatagrams::run(unix_datagram::bind(&at)) {
      Ok(socket) => socket,
      Err(bind_fault) => bind_after_stale_socket(&at, bind_fault)?,
    };
    run_shared(unix_datagram::nonblocking(), &socket)?;

    Ok(socket)
  }

  pub fn take(self) -> io::Result<()> {
    self.send(1)
  }

  pub fn release_peer(self) -> io::Result<()> {
    let other = match self {
      Self::Bar => Self::Popups,
      Self::Popups => Self::Bar,
      Self::ScreenSelection => return Ok(()),
    };

    other.send(0)
  }

  fn send(self, message: u8) -> io::Result<()> {
    let socket = LocalDatagrams::run(unix_datagram::unbound())?;
    run_shared(unix_datagram::nonblocking(), &socket)?;
    let at = self.path()?;
    run_shared(unix_datagram::send_to(&[message], at), &socket)?;

    Ok(())
  }
}

fn bind_after_stale_socket(at: &Path, bind_fault: io::Error) -> io::Result<UnixDatagram> {
  match bind_fault.kind().cmp(&io::ErrorKind::AddrInUse) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(bind_fault),
  }

  let probe = LocalDatagrams::run(unix_datagram::unbound())?;
  let probe_fault = match run_shared(unix_datagram::connect(at), &probe) {
    Ok(()) => return Err(bind_fault),
    Err(fault) => fault,
  };

  match probe_fault.kind().cmp(&io::ErrorKind::ConnectionRefused) {
    std::cmp::Ordering::Equal => console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(at),
    )?,
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(bind_fault),
  }

  LocalDatagrams::run(unix_datagram::bind(at))
}

pub fn heard(socket: &UnixDatagram) -> io::Result<Option<Request>> {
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
    let (sending, listening) = UnixDatagram::pair()?;
    listening.set_nonblocking(true)?;
    let empty = heard(&listening)?;
    assert_eq!(empty, None);
    sending.send(&[1])?;
    sending.send(&[0, 0])?;
    let last_valid = heard(&listening)?;
    assert_eq!(last_valid, Some(Request::Take));
    sending.send(&[1])?;
    sending.send(&[0])?;
    let last_request = heard(&listening)?;
    assert_eq!(last_request, Some(Request::Release));

    Ok(())
  }
}
