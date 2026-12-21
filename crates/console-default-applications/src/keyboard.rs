//! Whether applications open or close the on-screen keyboard automatically.

use console_core_atomic_writes::Effect;
use console_core_never::Never;
pub use console_defaults::{LocalDefaults, Store};

#[derive(Clone, Copy)]
pub enum Automatic {
  On,
  Off,
}

#[derive(Clone, Copy)]
pub enum AutomaticAction {
  Open,
  Close,
}

impl AutomaticAction {
  fn key(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Open => "automatic-on-screen-keyboard",
      Self::Close => "automatic-close-on-screen-keyboard",
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn setting<SettingsStore: Store>(self) -> impl Effect<Automatic, Never, SettingsStore> {
    move |settings: &mut SettingsStore| {
      let Ok(key) = self.key();
      let Ok(saved) = console_defaults::setting(key).run(settings);

      Ok(match saved.as_deref() {
        Some("off") => Automatic::Off,
        Some(_) | None => Automatic::On,
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn choose<SettingsStore: Store>(
    self,
    automatic: Automatic,
  ) -> impl Effect<(), Never, SettingsStore> {
    move |settings: &mut SettingsStore| {
      let Ok(key) = self.key();
      let value = match automatic {
        Automatic::On => "on",
        Automatic::Off => "off",
      };

      console_defaults::set(console_defaults::Setting { key, value }).run(settings)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn automatic<SettingsStore: Store>() -> impl Effect<Automatic, Never, SettingsStore> {
  AutomaticAction::Open.setting()
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose<SettingsStore: Store>(
  automatic: Automatic,
) -> impl Effect<(), Never, SettingsStore> {
  AutomaticAction::Open.choose(automatic)
}
