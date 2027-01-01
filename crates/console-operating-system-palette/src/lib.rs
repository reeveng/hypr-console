//! Supply the local operating system's palette sources.

use std::io;

use console_core_color::palette::{Appearance, ThemeSettings, WearingError};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_device_palette::{Installation, Sources};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generation {
  Write,
  Check,
}

pub type Generate = fn(Generation) -> Result<std::process::ExitCode, Box<dyn std::error::Error>>;

cfg_select! {
  unix => {
    pub mod configuration;
    mod generator;
    mod installation;
    mod measure;
    pub mod palette;
    pub mod region;
    mod report;
    pub mod spend;
    pub mod terminal;
    pub mod wear;
    pub use installation::SPENT;
    pub const GENERATE: Option<Generate> = Some(|request| generator::run(request).map_err(Into::into));
  }
  _ => {
    #[path = "unsupported_installation.rs"]
    mod installation;
    pub const GENERATE: Option<Generate> = None;
  }
}

#[cfg(target_os = "linux")]
mod portal;

pub struct LocalPalette;

impl LocalPalette {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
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
      target_os = "linux" => portal::preferred().run(&mut console_bus_freedesktop::connection::LocalBus),
      any(target_os = "macos", windows) => console_operating_system::desktop_appearance::local(),
      _ => Ok(Appearance::default()),
    }
  }
}
