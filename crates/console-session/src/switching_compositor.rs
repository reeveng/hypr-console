//! The compositor switch socket belongs to the current graphical login.

use std::io;
use std::path::PathBuf;

use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_operating_system_linux::unix_stream::{LocalSocket, connect};

use crate::Effect;

pub const SOCKET: &str = "CONSOLE_COMPOSITOR_SWITCH";
pub const REQUEST: &str = "--switch-compositor";
pub const CONTROL_RECORD: &str = "control";

#[must_use]
pub fn socket<Places: Locations>() -> impl Effect<Option<PathBuf>, Never, Places> {
  |places: &mut Places| {
    let Ok(value) = places.variable(SOCKET);
    Ok(value.map(PathBuf::from).filter(|path| path.is_absolute()))
  }
}

pub fn request() -> io::Result<()> {
  let Ok(socket) = socket().run(&mut LocalPlaces);
  let at = socket
    .ok_or_else(|| io::Error::other("compositor switching is unavailable in this session"))?;
  let connection = LocalSocket::run(connect(&at))?;
  drop(connection);

  Ok(())
}
