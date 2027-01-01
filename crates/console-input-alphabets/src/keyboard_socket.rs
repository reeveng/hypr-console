//! The settings notification sent to the on-screen keyboard for this display.
//!
//! A native display can include its entire private directory. Hash its path
//! so the notification socket fits the Unix socket address length limit.

use console_device_locations::{LocalPlaces, Locations};
use std::io;
use std::path::{Path, PathBuf};

pub use console_operating_system_atomic_writes::Effect;
pub use console_core_interprocess_communication::datagram::Delivery;
use console_core_never::Never;

pub const NAME: &str = "console-keyboard";
pub const RELOAD_LAYOUTS: &str = "reload-layouts";
pub const TOGGLE: &str = "toggle";

#[doc = "A socket line must identify exactly one supported command after trimming whitespace."]
pub fn decode<Command: Copy>(
  line: &str,
  commands: &[Command],
  word: fn(Command) -> Result<&'static str, Never>,
) -> Result<Option<Command>, Never> {
  let Ok(found) = console_core_schema::unique_by_key(commands, line.trim(), |command| {
    let Ok(spelling) = word(*command);
    spelling
  })
  .run(&mut ());
  Ok(found.copied())
}

pub fn filename(display: &str) -> Result<String, Never> {
  Ok(match display {
    "" => format!("{NAME}.sock"),
    name => match Path::new(name).is_absolute().then_some(name) {
      Some(path) => {
        use std::hash::{Hash, Hasher};

        let mut hash = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hash);

        format!("{NAME}-%2F{:016x}.sock", hash.finish())
      }
      None => {
        let component = name
          .replace('%', "%25")
          .replace('/', "%2F")
          .replace('\0', "%00");

        format!("{NAME}-{component}.sock")
      }
    },
  })
}

struct SocketName(String);

impl AsRef<Path> for SocketName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn socket<LocationService: Locations>() -> impl Effect<Option<PathBuf>, Never, LocationService>
{
  |locations: &mut LocationService| {
    let Ok(runtime) = console_device_locations::application_runtime().run(locations);
    let Ok(configured) = console_device_locations::wayland_display().run(locations);
    let display = match configured.as_deref().and_then(|name| name.to_str()) {
      Some(name) => name,
      None => "",
    };
    let Ok(name) = filename(display);

    Ok(runtime.map(|directory| directory.join(SocketName(name))))
  }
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
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Connection for LocalKeyboardSocket {
  type Places = LocalPlaces;

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn send(&mut self, at: &Path, word: &str, delivery: Delivery) -> io::Result<()> {
    console_operating_system_unix::unix_datagram::send_to(at, word.as_bytes(), delivery)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn reload<SocketService: Connection>() -> impl Effect<(), io::Error, SocketService> {
  send(RELOAD_LAYOUTS)
}

#[must_use = "this effect does nothing until it is run"]
pub fn toggle<SocketService: Connection>() -> impl Effect<(), io::Error, SocketService> {
  send(TOGGLE)
}

#[must_use = "this effect does nothing until it is run"]
fn send<SocketService: Connection>(word: &str) -> impl Effect<(), io::Error, SocketService> {
  move |connection: &mut SocketService| {
    let Ok(configured) = socket().run(connection.locations());
    let at =
      configured.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no keyboard socket"))?;

    connection.send(&at, word, Delivery::Nonblocking)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn private_displays_get_distinct_short_socket_names() {
    let root = "/run/user/1000/console";
    let Ok(one) =
      filename("/run/user/1000/console-wl-1234567-0123456789abcdef0123456789abcdef/w");
    let Ok(two) =
      filename("/run/user/1000/console-wl-1234567-0123456789abcdef0123456789abcdee/w");
    assert_ne!(one, two);
    assert!(Path::new(root).join(SocketName(one)).as_os_str().len() < 108);
  }
}
