//! The compositor switch socket belongs to the current graphical login.

use console_core_iteration::reject::*;
use std::io;
use std::path::PathBuf;

use console_core_never::Never;
use console_device_locations::Locations;
use console_operating_system::unix_stream::{Connector, connect};

use crate::Effect;

pub const SOCKET: &str = "CONSOLE_COMPOSITOR_SWITCH";
pub const REQUEST: &str = "--switch-compositor";
pub use console_compositor::native::CONTROL_RECORD;

#[must_use = "this effect does nothing until it is run"]
pub fn socket<Places: Locations>() -> impl Effect<Option<PathBuf>, Never, Places> {
  |places: &mut Places| {
    let Ok(value) = places.variable(SOCKET);
    Ok(value.map(PathBuf::from).reject(|path| !path.is_absolute()))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn request<Places: Locations, Sockets: Connector>()
-> impl Effect<(), io::Error, (Places, Sockets)> {
  |(places, sockets): &mut (Places, Sockets)| {
    let Ok(socket) = socket().run(places);
    let at = socket
      .ok_or_else(|| io::Error::other("compositor switching is unavailable in this session"))?;
    let connection = connect(&at).run(sockets)?;
    drop(connection);
    Ok(())
  }
}
