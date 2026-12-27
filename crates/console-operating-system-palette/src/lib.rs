//! Supply the local operating system's palette sources.

use std::io;

use console_core_color::palette::{Appearance, ThemeSettings, WearingError};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_palette::{Installation, Sources};

#[cfg(unix)]
pub mod configuration;
#[cfg(unix)]
mod installation;
#[cfg(unix)]
pub mod palette;
#[cfg(unix)]
pub mod region;
#[cfg(unix)]
pub mod spend;
#[cfg(unix)]
pub mod terminal;
#[cfg(unix)]
pub mod wear;
#[cfg(unix)]
pub use installation::SPENT;
#[cfg(not(unix))]
#[path = "unsupported_installation.rs"]
mod installation;

#[cfg(target_os = "linux")]
mod portal;

pub struct LocalPalette;

impl LocalPalette {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Sources for LocalPalette {
  fn installed(&mut self, location: Installation) -> Result<Option<String>, WearingError> {
    installation::installed(location)
  }

  fn configured(&mut self) -> Result<Option<ThemeSettings>, Never> {
    installation::configured()
  }

  fn save(&mut self, settings: &ThemeSettings) -> io::Result<()> {
    installation::save(settings)
  }

  fn desktop(&mut self) -> Result<Appearance, Never> {
    cfg_select! {
      target_os = "linux" => portal::preferred().run(&mut console_bus::connection::LocalBus),
      target_os = "macos" => console_operating_system::desktop_appearance::local(),
      windows => console_operating_system::desktop_appearance::local(),
      _ => Ok(Appearance::default()),
    }
  }
}
