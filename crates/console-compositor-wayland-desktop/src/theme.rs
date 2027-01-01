//! Resolve the desktop palette at startup and when preferences change.
use console_core_color::{Rgba, palette::ThemeSettings};
use console_core_never::Never;
use console_operating_system_atomic_writes::{Effect, Reader};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DesktopColors {
  pub active: [u8; 3],
  pub inactive: [u8; 3],
  pub background: [u8; 3],
}

impl Default for DesktopColors {
  fn default() -> Self {
    let Ok(colors) = console_device_palette::bundled_colors();
    let Ok(defaults) = Self::from_palette(&colors);
    defaults
  }
}

impl DesktopColors {
  fn from_palette(colors: &BTreeMap<String, String>) -> Result<Self, Never> {
    let rgb = |role: &str| match colors.get(role).map(|hex| Rgba::of(hex)) {
      Some(Ok(color)) => [color.red, color.green, color.blue],
      Some(Err(fault)) => {
        console_core_logging::warn!("compositor: invalid palette color {role}: {fault}");
        [0; 3]
      }
      None => {
        console_core_logging::warn!("compositor: missing palette color {role}");
        [0; 3]
      }
    };

    Ok(Self {
      active: rgb("pink"),
      inactive: rgb("edge"),
      background: rgb("night"),
    })
  }

  pub fn load(path: Option<&Path>, files: &mut impl Reader) -> io::Result<Self> {
    let at = match path {
      Some(at) => at,
      None => return Ok(Self::default()),
    };
    let Ok(stored) = console_operating_system_atomic_writes::read(at).run(files);

    match stored {
      console_operating_system_atomic_writes::Stored::Text(written) => {
        Self::from_settings(&written)
      }
      console_operating_system_atomic_writes::Stored::Absent => Ok(Self::default()),
      console_operating_system_atomic_writes::Stored::Failed(fault) => {
        Err(io::Error::other(fault))
      }
    }
  }

  fn from_settings(written: &str) -> io::Result<Self> {
    let Ok(settings) = ThemeSettings::read(written);
    let colors = console_device_palette::bundled_with(&settings).map_err(io::Error::other)?;
    let Ok(resolved) = Self::from_palette(&colors);
    Ok(resolved)
  }
}
