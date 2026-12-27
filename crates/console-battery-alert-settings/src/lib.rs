//! Load and store battery alert thresholds in the current user's Console defaults.

#![forbid(unsafe_code)]

use console_battery::alert_settings::{AlertSettings, Effect};
use console_battery::{Levels, Step, UnreadLevel};
use console_core_atomic_writes::{LocalFiles, text_or_empty};
use console_core_never::Never;
use console_defaults::{LocalDefaults, Setting, set, where_};

pub struct LocalAlertSettings;

impl LocalAlertSettings {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl AlertSettings for LocalAlertSettings {
  fn levels(&mut self) -> Result<Levels, Never> {
    let Ok(at) = LocalDefaults::run(where_());
    let said = match at.map(|path| LocalFiles::run(text_or_empty(&path))) {
      Some(Ok(said)) => said,
      None => String::new(),
      Some(Err(fault)) => {
        console_core_logging::warn!("console-battery: {fault}");

        String::new()
      }
    };

    parse_levels(&said)
  }

  fn save_level(&mut self, step: Step, level: i32) -> Result<(), Never> {
    let Ok(key) = step.key();

    LocalDefaults::run(set(Setting {
      key,
      value: &level.to_string(),
    }))
  }
}

pub fn parse_levels(said: &str) -> Result<Levels, Never> {
  Levels::read_reporting(said, |UnreadLevel { key, value, fault }| {
    console_core_logging::warn!("console-battery: {key}: {value:?}: {fault}");
  })
}
