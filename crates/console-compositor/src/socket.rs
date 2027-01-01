//! Where the compositor listens, and a question asked there without `hyprctl`.
//!
//! `hyprctl` is a client of a socket and nothing more: it writes one line to
//! `.socket.sock` in the instance's directory, reads until the compositor
//! closes it, and prints what came back. Every question this desktop asked went
//! through it, so every question was a fork and an exec before it was a
//! question -- three of them each time the bar looked at the compositor, and one
//! for every press of a shoulder. The controller had started dropping a press
//! whose `hyprctl` from the last one was still running, which is a desktop
//! losing what somebody did to hide what it cost to hear it.
//!
//! So the line is written here, in `hyprctl`'s own spelling -- `j/layers`,
//! `/dispatch ...` -- which is what it was watched writing, and the answer is
//! the same bytes it would have printed. A caller that is handed a `Command`
//! still has `hyprctl`, because a nested desktop is told where its compositor
//! is through that command's environment rather than this one's.
//!
//! Where the event socket is lives here too. It is the same directory and the
//! same instance, and it was being worked out in `console-device-visibility` beside the
//! one question this crate had never asked for itself.
//!
//! A compositor that has stopped answering is waited on for [`PATIENCE`] and no
//! longer. The controller asks from inside its loop, and a loop blocked behind
//! a hung compositor is a pad that stops reading sticks as well.

use console_device_locations::{LocalPlaces, Locations};
use console_core_time::Duration;
use console_operating_system::unix_stream::LocalSocket;
use std::io::Write;
use std::path::{Path, PathBuf};

use console_core_words::Words;
use console_operating_system::unix_stream::{Within, connect};

use crate::Effect;

pub const PATIENCE: Duration = Duration::from_secs(1);

const ANSWER_BYTES: u32 = 16 * 1024 * 1024;

pub const DIRECTORY: &str = "hypr";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Socket {
  #[words(word = ".socket.sock")]
  Requests,
  #[words(word = ".socket2.sock")]
  Events,
}

impl AsRef<Path> for Socket {
  fn as_ref(&self) -> &Path {
    let Ok(name) = self.word();

    Path::new(name)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unplaced {
  Sessionless,
  Compositorless,
  UsesConsoleControl,
}

impl std::fmt::Display for Unplaced {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unplaced::Sessionless => write!(
        to,
        "XDG_RUNTIME_DIR: nothing says where this session keeps its sockets"
      ),
      Unplaced::Compositorless => write!(
        to,
        "HYPRLAND_INSTANCE_SIGNATURE: nothing says which compositor this is"
      ),
      Unplaced::UsesConsoleControl => write!(to, "this session uses Console compositor control"),
    }
  }
}

impl std::error::Error for Unplaced {}

struct InstanceName(String);

impl InstanceName {
  fn new(signature: String) -> Result<Self, Unplaced> {
    (match signature.as_str() {
      "" | "." | ".." => false,
      _ => !signature.contains(['/', '\0']),
    })
    .then_some(Self(signature))
    .ok_or(Unplaced::Compositorless)
  }
}

impl AsRef<Path> for InstanceName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[derive(Debug)]
pub enum SocketError {
  Unplaced(Unplaced),
  Unreachable(PathBuf, std::io::Error),
  Unwritten(PathBuf, std::io::Error),
  Unread(PathBuf, std::io::Error),
}

impl std::fmt::Display for SocketError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      SocketError::Unplaced(why) => write!(to, "{why}"),
      SocketError::Unreachable(at, fault) => write!(to, "{}: {fault}", at.display()),
      SocketError::Unwritten(at, fault) => write!(to, "{}: asking: {fault}", at.display()),
      SocketError::Unread(at, fault) => {
        write!(to, "{}: reading the answer: {fault}", at.display())
      }
    }
  }
}

impl std::error::Error for SocketError {}

pub trait Connection {
  type Places: Locations;

  fn locations(&mut self) -> &mut Self::Places;

  fn exchange(&mut self, at: &Path, line: &str) -> Result<Vec<u8>, SocketError>;

  fn native_control(&mut self) -> Result<Option<PathBuf>, console_core_never::Never> {
    Ok(None)
  }

  #[doc = "Only providers that expose a native endpoint can accept a guarded stop."]
  fn stop_when_unlocked(
    &mut self,
    _at: &Path,
  ) -> Result<crate::native::GuardedStop, crate::native::Error> {
    Err(crate::native::Error::Unsupported)
  }
}

pub struct LocalCompositor(LocalPlaces);

impl LocalCompositor {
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

impl Default for LocalCompositor {
  fn default() -> Self {
    Self(LocalPlaces)
  }
}

impl Connection for LocalCompositor {
  type Places = LocalPlaces;

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.0
  }

  fn exchange(&mut self, at: &Path, line: &str) -> Result<Vec<u8>, SocketError> {
    exchange(at, line)
  }

  fn native_control(&mut self) -> Result<Option<PathBuf>, console_core_never::Never> {
    let Ok(configured) = self.0.variable(crate::native::CONTROL_ENV);

    Ok(configured.map(PathBuf::from))
  }

  fn stop_when_unlocked(
    &mut self,
    at: &Path,
  ) -> Result<crate::native::GuardedStop, crate::native::Error> {
    crate::native::LocalDatagrams::run(crate::native::stop_when_unlocked(at))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn socket<CompositorConnection: Connection>(
  which: Socket,
) -> impl Effect<PathBuf, Unplaced, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(native) = connection.native_control();
    let Ok(placed) = native_socket(native, which);

    match placed {
      NativeSocket::Events(path) => Ok(path),
      NativeSocket::Requests => Err(Unplaced::UsesConsoleControl),
      NativeSocket::Hyprland => hyprland_socket(connection, which),
    }
  }
}

enum NativeSocket {
  Events(PathBuf),
  Requests,
  Hyprland,
}

fn native_socket(
  native: Option<PathBuf>,
  which: Socket,
) -> Result<NativeSocket, console_core_never::Never> {
  Ok(match (native, which) {
    (Some(endpoint), Socket::Events) => NativeSocket::Events(endpoint.with_extension("events")),
    (Some(_endpoint), Socket::Requests) => NativeSocket::Requests,
    (None, _) => NativeSocket::Hyprland,
  })
}

fn hyprland_socket<CompositorConnection: Connection>(
  connection: &mut CompositorConnection,
  which: Socket,
) -> Result<PathBuf, Unplaced> {
  let locations = connection.locations();
  let Ok(configured_runtime) = console_device_locations::runtime().run(locations);
  let Ok(instance) = crate::instance().run(locations);
  let runtime = configured_runtime.ok_or(Unplaced::Sessionless)?;
  let signature = instance.ok_or(Unplaced::Compositorless)?;
  let directory = instance_directory(&runtime, &signature)?;

  Ok(directory.join(which))
}

pub fn instance_directory(runtime: &Path, signature: &str) -> Result<PathBuf, Unplaced> {
  let name = InstanceName::new(signature.to_owned())?;

  Ok(runtime.join(DIRECTORY).join(name))
}

#[must_use = "this effect does nothing until it is run"]
pub fn send<CompositorConnection: Connection>(
  line: &str,
) -> impl Effect<Vec<u8>, SocketError, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let at = socket(Socket::Requests)
      .run(connection)
      .map_err(SocketError::Unplaced)?;

    send_at(&at, line).run(connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn send_at<CompositorConnection: Connection>(
  at: &Path,
  line: &str,
) -> impl Effect<Vec<u8>, SocketError, CompositorConnection> {
  move |connection: &mut CompositorConnection| connection.exchange(at, line)
}

fn exchange(at: &Path, line: &str) -> Result<Vec<u8>, SocketError> {
  let stream = connect(at)
    .run(&mut LocalSocket)
    .map_err(|fault| SocketError::Unreachable(at.to_path_buf(), fault))?;
  let mut timed = console_operating_system::unix_stream::SystemMonotonicClock::run(Within::new(
    &stream, PATIENCE,
  ))
  .map_err(|fault| SocketError::Unreachable(at.to_path_buf(), fault))?;

  timed
    .write_all(line.as_bytes())
    .map_err(|fault| SocketError::Unwritten(at.to_path_buf(), fault))?;

  console_core_bounded_reads::run(timed, console_core_bounded_reads::bytes(ANSWER_BYTES))
    .map_err(std::io::Error::from)
    .map_err(|fault| SocketError::Unread(at.to_path_buf(), fault))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_instance_must_name_one_socket_directory() -> Result<(), Unplaced> {
    for refused in ["", ".", "..", "/outside", "other/instance", "with\0nul"] {
      assert!(matches!(
        InstanceName::new(refused.to_string()),
        Err(Unplaced::Compositorless)
      ));
    }

    let instance = InstanceName::new("hyprland_123_456".to_string())?;

    assert_eq!(
      Path::new("hypr").join(instance).join(Socket::Requests),
      Path::new("hypr/hyprland_123_456/.socket.sock")
    );

    Ok(())
  }
}

#[cfg(test)]
mod logout_tests {
  use super::*;
  use crate::DispatchResult;
  use crate::native::{Error, GuardedStop};
  use console_core_never::Never;

  struct Host {
    places: LocalPlaces,
    stops: Vec<PathBuf>,
    response: GuardedStop,
  }

  impl Connection for Host {
    type Places = LocalPlaces;

    fn locations(&mut self) -> &mut LocalPlaces {
      &mut self.places
    }

    fn exchange(&mut self, _: &Path, _: &str) -> Result<Vec<u8>, SocketError> {
      Err(SocketError::Unplaced(Unplaced::UsesConsoleControl))
    }

    fn native_control(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("test-control")))
    }

    fn stop_when_unlocked(&mut self, at: &Path) -> Result<GuardedStop, Error> {
      self.stops.push(at.to_owned());
      Ok(self.response)
    }
  }

  #[test]
  fn logout_uses_the_supplied_control_connection_once() {
    let refused = DispatchResult::Failure("unlock before logging out".to_owned());

    for (response, expected) in [
      (GuardedStop::RefusedWhileSecuring, &refused),
      (GuardedStop::RefusedWhileLocked, &refused),
      (GuardedStop::Accepted, &DispatchResult::Success),
    ] {
      let mut host = Host {
        places: LocalPlaces,
        stops: Vec::new(),
        response,
      };
      let request = crate::exit();
      assert!(host.stops.is_empty());
      let Ok(actual) = request.run(&mut host);
      assert_eq!(&actual, expected);
      assert_eq!(host.stops, [PathBuf::from("test-control")]);
    }
  }
}
