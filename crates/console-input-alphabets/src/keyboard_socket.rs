//! The settings notification sent to the on-screen keyboard for this display.

use console_core_places::{LocalPlaces, Locations};
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

pub use console_core_atomic_writes::Effect;
use console_core_never::Never;

pub const NAME: &str = "console-keyboard";
pub const RELOAD_LAYOUTS: &str = "reload-layouts";
pub const TOGGLE: &str = "toggle";

pub fn filename(display: &str) -> Result<String, Never> {
  Ok(match display {
    "" => format!("{NAME}.sock"),
    display_2 => {
      let component = display_2
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('\0', "%00");

      format!("{NAME}-{component}.sock")
    }
  })
}

struct SocketName(String);

impl AsRef<Path> for SocketName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[must_use]
pub fn socket<LocationService: Locations>() -> impl Effect<Option<PathBuf>, Never, LocationService>
{
  |locations: &mut LocationService| {
    let Ok(runtime) = console_core_places::application_runtime().run(locations);
    let Ok(configured) = console_core_places::wayland_display().run(locations);
    let display = match configured.as_deref().and_then(|name| name.to_str()) {
      Some(name) => name,
      None => "",
    };
    let Ok(name) = filename(display);

    Ok(runtime.map(|directory| directory.join(SocketName(name))))
  }
}

#[derive(Clone, Copy)]
pub enum Delivery {
  Blocking,
  Nonblocking,
}

pub trait Connection {
  type Places: Locations;

  fn locations(&mut self) -> &mut Self::Places;

  fn send(&mut self, at: &Path, word: &str, delivery: Delivery) -> io::Result<()>;
}

pub struct LocalKeyboardSocket {
  places: LocalPlaces,
}

impl Default for LocalKeyboardSocket {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
    }
  }
}

impl LocalKeyboardSocket {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self::default())
  }
}

impl Connection for LocalKeyboardSocket {
  type Places = LocalPlaces;

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn send(&mut self, at: &Path, word: &str, delivery: Delivery) -> io::Result<()> {
    let sender = UnixDatagram::unbound()?;

    match delivery {
      Delivery::Nonblocking => sender.set_nonblocking(true)?,
      Delivery::Blocking => {}
    }

    sender.send_to(word.as_bytes(), at).map(|_| ())
  }
}

#[must_use]
pub fn reload<SocketService: Connection>() -> impl Effect<(), io::Error, SocketService> {
  send(RELOAD_LAYOUTS)
}

#[must_use]
pub fn toggle<SocketService: Connection>() -> impl Effect<(), io::Error, SocketService> {
  send(TOGGLE)
}

#[must_use]
fn send<SocketService: Connection>(word: &str) -> impl Effect<(), io::Error, SocketService> {
  move |connection: &mut SocketService| {
    let Ok(configured) = socket().run(connection.locations());
    let at =
      configured.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no keyboard socket"))?;

    connection.send(&at, word, Delivery::Nonblocking)
  }
}
