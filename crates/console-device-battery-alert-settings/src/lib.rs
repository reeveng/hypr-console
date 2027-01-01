//! Load and store battery alert thresholds in the current user's Console defaults.

#![forbid(unsafe_code)]

use console_core_battery::alert_settings::{AlertSettings, Effect};
use console_core_battery::{Levels, NEVER, Step, UnreadLevel};
use console_core_never::Never;
use console_core_schema::Integer;
use console_device_preferences::{LocalDefaults, Preference, Store, where_};
use std::path::Path;

pub struct LocalAlertSettings;

impl LocalAlertSettings {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl AlertSettings for LocalAlertSettings {
  fn levels(&mut self) -> Result<Levels, Never> {
    let Ok(at) = LocalDefaults::run(where_());

    match at {
      Some(path) => LocalDefaults::run(levels_at(&path)),
      None => Ok(Levels::default()),
    }
  }

  fn save_level(&mut self, step: Step, level: i32) -> Result<(), Never> {
    let Ok(key) = step.key();
    let Ok(fallback) = step.at();
    let preference = Preference {
      key,
      fallback,
      schema: Integer(NEVER..=100),
    };
    LocalDefaults::run(preference.choose(level))
  }
}

#[must_use = "read thresholds under the requested user's configuration directory"]
pub fn levels_at<S: Store>(at: &Path) -> impl Effect<Levels, Never, S> {
  move |store: &mut S| match store.read(at) {
    Ok(settings) => parse_levels(&settings),
    Err(fault) => {
      console_core_logging::warn!("console-battery: {fault}");
      Ok(Levels::default())
    }
  }
}

pub fn parse_levels(said: &str) -> Result<Levels, Never> {
  Levels::read_reporting(said, |UnreadLevel { key, value, fault }| {
    console_core_logging::warn!("console-battery: {key}: {value:?}: {fault}");
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};

  #[test]
  fn both_readers_inherit_unspecified_levels_from_the_same_factory()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = LocalTemporaryDirectories::run(fresh("battery-thresholds"))?;
    let at = folder.join(console_device_preferences::NAMED);
    let factory = folder.join(console_device_preferences::FACTORY);
    LocalFiles::run(whole(
      &factory,
      b"battery-low=35\nbattery-lower=20\nbattery-protect=6\n",
    ))?;
    assert_eq!(
      LocalDefaults::run(levels_at(&at)),
      Ok(Levels {
        low: 35,
        lower: 20,
        protect: 6
      })
    );
    LocalFiles::run(whole(&at, b"battery-lower=12\n"))?;
    assert_eq!(
      LocalDefaults::run(levels_at(&at)),
      Ok(Levels {
        low: 35,
        lower: 12,
        protect: 6
      })
    );
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }
}
