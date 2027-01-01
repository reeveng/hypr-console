//! Where the pool is, said once.

use console_device_locations::Locations;
use std::path::PathBuf;

use std::fmt;

pub const SOCKET: &str = "events.sock";

#[derive(Debug)]
pub struct Sessionless;

impl fmt::Display for Sessionless {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      to,
      "XDG_RUNTIME_DIR: nothing says where this session keeps its sockets"
    )
  }
}

impl std::error::Error for Sessionless {}

use console_core_effect::portable::Effect;

#[must_use = "this effect does nothing until it is run"]
pub fn socket<LocationService: Locations>() -> impl Effect<PathBuf, Sessionless, LocationService>
{
  |locations: &mut LocationService| {
    let Ok(configured) = console_device_locations::application_runtime().run(locations);
    let runtime = configured.ok_or(Sessionless)?;

    Ok(runtime.join(SOCKET))
  }
}
