//! Locations, pattern files, and defaults supplied to lock screen effects.

use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_device_preferences::{LocalDefaults, Setting, Store, Unread};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader};

pub trait Preferences: Store {
  type Places: Locations;
  type Files: Reader;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;
}

pub struct LocalPreferences {
  places: LocalPlaces,
  files: LocalFiles,
  defaults: LocalDefaults,
}

impl LocalPreferences {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalPreferences {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
      defaults: LocalDefaults,
    }
  }
}

impl Preferences for LocalPreferences {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

impl Store for LocalPreferences {
  fn path(&mut self) -> Result<Option<PathBuf>, Never> {
    self.defaults.path()
  }

  fn read(&mut self, at: &Path) -> Result<String, Unread> {
    self.defaults.read(at)
  }

  fn set(&mut self, at: &Path, setting: Setting<'_>) -> Result<(), Never> {
    self.defaults.set(at, setting)
  }

  fn try_set(&mut self, at: &Path, setting: Setting<'_>) -> std::io::Result<()> {
    self.defaults.try_set(at, setting)
  }
}
