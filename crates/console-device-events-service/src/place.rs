//! The daemon's event socket location.

use std::path::PathBuf;

use console_device_locations::Locations;
use console_operating_system::Effect;
use console_operating_system::events::place;
pub use console_operating_system::events::place::SOCKET;

use crate::Unserved;

#[must_use = "this effect does nothing until it is run"]
pub fn socket<LocationService: Locations>() -> impl Effect<PathBuf, Unserved, LocationService> {
  |locations: &mut LocationService| {
    place::socket()
      .run(locations)
      .map_err(|_missing| Unserved::Sessionless)
  }
}
