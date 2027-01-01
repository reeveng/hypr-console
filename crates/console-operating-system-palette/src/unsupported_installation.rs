//! Hosts without an installed Console theme use desktop appearance or bundled colors.

use std::io;

use console_core_color::palette::{ThemeSettings, WearingError};
use console_core_never::Never;
use console_device_palette::Installation;

pub(super) fn installed(_location: Installation) -> Result<Option<String>, WearingError> {
  Ok(None)
}

pub(super) fn configured() -> Result<Option<ThemeSettings>, Never> {
  Ok(None)
}

pub(super) fn save(_settings: &ThemeSettings) -> io::Result<()> {
  Err(io::Error::from(io::ErrorKind::Unsupported))
}
