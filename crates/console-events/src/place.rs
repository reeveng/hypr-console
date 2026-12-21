//! The daemon's event socket location.

use std::path::PathBuf;

use console_core_places::Locations;
use console_operating_system_linux::Effect;
use console_operating_system_linux::events::place;
pub use console_operating_system_linux::events::place::SOCKET;

use crate::Unserved;

#[must_use = "this effect does nothing until it is run"]
pub fn socket<LocationService: Locations>() -> impl Effect<PathBuf, Unserved, LocationService> {
  |locations: &mut LocationService| {
    place::socket()
      .run(locations)
      .map_err(|_missing| Unserved::Sessionless)
  }
}
