//! Inactivity preferences shared by Settings and the idle service.

use console_battery::PowerSource;
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_atomic_writes::Effect;
use console_core_never::Never;
use console_defaults::{Setting, Store};

use crate::LockScreen;

pub mod policy;
pub mod service;

pub const SERVICE: &str = "console-idle.service";
const SUSPEND_SETTING: &str = "lock-screen-on-suspend";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delay(Option<u32>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidDelay;

impl Default for Delay {
  fn default() -> Self {
    Self(Some(300))
  }
}

impl Delay {
  pub const MAX_SECONDS: u32 = u32::MAX / 1000;
  pub const NEVER: Self = Self(None);
  pub const PRESETS: [(Self, &'static str); 6] = [
    (Self(Some(30)), "30 seconds"),
    (Self(Some(60)), "1 minute"),
    (Self(Some(120)), "2 minutes"),
    (Self(Some(300)), "5 minutes"),
    (Self(Some(600)), "10 minutes"),
    (Self::NEVER, "Never"),
  ];

  #[must_use]
  fn from_seconds(seconds: u32) -> core::result::Result<Option<Self>, Never> {
    Ok(
      (1..=Self::MAX_SECONDS)
        .contains(&seconds)
        .then_some(Self(Some(seconds))),
    )
  }

  #[must_use]
  pub fn seconds(self) -> Result<Option<u32>, Never> {
    Ok(self.0)
  }

  pub fn milliseconds(self) -> Result<Option<u32>, Never> {
    Ok(self.0.map(|seconds| seconds.within_limits_multiply(1000)))
  }

  pub fn custom(text: &str) -> Result<Self, InvalidDelay> {
    let trimmed = text.trim();
    let (amount, factor) = match trimmed.strip_suffix('h') {
      Some(hours) => (hours, 3600),
      None => match trimmed.strip_suffix('m') {
        Some(minutes) => (minutes, 60),
        None => {
          let Ok(stru) = Self::custom_strip_suffix(trimmed);
          stru
        }
      },
    };
    Self::custom_with_factor(amount, factor)
  }

  fn custom_strip_suffix(trimmed: &str) -> core::result::Result<(&str, u32), Never> {
    Ok(match trimmed.strip_suffix('s') {
      Some(seconds) => (seconds, 1),
      None => (trimmed, 1),
    })
  }

  fn custom_with_factor(amount: &str, factor: u32) -> Result<Self, InvalidDelay> {
    let amount_2 = amount.trim_end().parse::<u32>().map_err(|_| InvalidDelay)?;
    let seconds = amount_2.checked_mul(factor).ok_or(InvalidDelay)?;
    let Ok(delay) = Self::from_seconds(seconds);

    delay.ok_or(InvalidDelay)
  }

  #[must_use]
  fn stored(text: &str) -> core::result::Result<Option<Self>, Never> {
    match text {
      "never" => Ok(Some(Self::NEVER)),
      _ => {
        let seconds = match text.parse::<u32>() {
          Ok(seconds) => seconds,
          Err(_invalid_seconds) => return Ok(None),
        };

        Self::from_seconds(seconds)
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Profile {
  General,
  OnBattery,
  PluggedIn,
}

impl From<PowerSource> for Profile {
  fn from(source: PowerSource) -> Self {
    match source {
      PowerSource::WithoutBattery => Self::General,
      PowerSource::OnBattery => Self::OnBattery,
      PowerSource::PluggedIn => Self::PluggedIn,
    }
  }
}

impl Profile {
  pub const ALL: [Self; 3] = [Self::General, Self::OnBattery, Self::PluggedIn];
}

#[must_use = "this effect does nothing until it is run"]
pub fn on_suspend<Dependency: Store>() -> impl Effect<LockScreen, Never, Dependency> {
  |settings: &mut Dependency| {
    let Ok(value) = console_defaults::setting(SUSPEND_SETTING).run(settings);

    crate::read_switch(SUSPEND_SETTING, value.as_deref())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose_on_suspend<Dependency: Store>(
  chosen: LockScreen,
) -> impl Effect<(), Never, Dependency> {
  crate::set_switch(SUSPEND_SETTING, chosen)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Action {
  Dim,
  Blank,
  Lock,
  Suspend,
}

impl Action {
  pub const ALL: [Self; 4] = [Self::Dim, Self::Blank, Self::Lock, Self::Suspend];

  fn key(self, profile: Profile) -> Result<&'static str, Never> {
    Ok(match (self, profile) {
      (Self::Dim, Profile::General) => "screen-dim-idle-delay",
      (Self::Dim, Profile::OnBattery) => "screen-dim-idle-delay-on-battery",
      (Self::Dim, Profile::PluggedIn) => "screen-dim-idle-delay-plugged-in",
      (Self::Blank, Profile::General) => "screen-blank-idle-delay",
      (Self::Blank, Profile::OnBattery) => "screen-blank-idle-delay-on-battery",
      (Self::Blank, Profile::PluggedIn) => "screen-blank-idle-delay-plugged-in",
      (Self::Lock, Profile::General) => "lock-screen-idle-delay",
      (Self::Lock, Profile::OnBattery) => "lock-screen-idle-delay-on-battery",
      (Self::Lock, Profile::PluggedIn) => "lock-screen-idle-delay-plugged-in",
      (Self::Suspend, Profile::General) => "system-suspend-idle-delay",
      (Self::Suspend, Profile::OnBattery) => "system-suspend-idle-delay-on-battery",
      (Self::Suspend, Profile::PluggedIn) => "system-suspend-idle-delay-plugged-in",
    })
  }

  fn stored(self, profile: Profile, settings: &mut impl Store) -> Result<Option<Delay>, Never> {
    let Ok(key) = self.key(profile);
    let Ok(value) = console_defaults::setting(key).run(settings);

    match value.as_deref() {
      Some(text) => Delay::stored(text),
      None => Ok(None),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn delay<Dependency: Store>(
    self,
    profile: Profile,
  ) -> impl Effect<Delay, Never, Dependency> {
    move |settings: &mut Dependency| {
      let Ok(preferred) = self.stored(profile, settings);

      match preferred {
        Some(delay) => return Ok(delay),
        None => {}
      }

      let Ok(general) = self.stored(Profile::General, settings);

      Ok(match general {
        Some(delay) => delay,
        None => match self {
          Self::Dim => Delay(Some(120)),
          Self::Blank | Self::Lock => Delay::default(),
          Self::Suspend => Delay(Some(600)),
        },
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn choose<Dependency: Store>(
    self,
    profile: Profile,
    delay: Delay,
  ) -> impl Effect<(), Never, Dependency> {
    move |settings: &mut Dependency| {
      let Ok(key) = self.key(profile);
      let Ok(seconds) = delay.seconds();
      let value = seconds.map_or_else(|| "never".to_owned(), |timeout| timeout.to_string());

      console_defaults::set(Setting { key, value: &value }).run(settings)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::{Path, PathBuf};

  #[derive(Default)]
  struct Settings(String);

  impl Store for Settings {
    fn path(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("/defaults")))
    }

    fn read(&mut self, _at: &Path) -> Result<String, console_defaults::Unread> {
      Ok(self.0.clone())
    }

    fn set(&mut self, _at: &Path, setting: Setting<'_>) -> Result<(), Never> {
      let Ok(updated) = console_defaults::with_setting(&self.0, setting);
      self.0 = updated;

      Ok(())
    }
  }

  #[test]
  fn accepts_custom_seconds_minutes_and_hours() -> Result<(), InvalidDelay> {
    for (input, seconds) in [("47", 47), ("90s", 90), (" 13 m ", 780), ("2h", 7200)] {
      let parsed = Delay::custom(input)?;
      assert_eq!(parsed.seconds(), Ok(Some(seconds)));
    }

    assert_eq!(
      Delay::custom(&Delay::MAX_SECONDS.to_string()),
      Ok(Delay(Some(Delay::MAX_SECONDS)))
    );

    for input in ["", "never", "0", "-1", "1.5m", "4294968", "99999999h"] {
      assert_eq!(Delay::custom(input), Err(InvalidDelay), "{input}");
    }

    Ok(())
  }

  #[test]
  fn existing_saved_delays_keep_their_meaning() {
    for (delay, _) in Delay::PRESETS {
      let Ok(timeout) = delay.seconds();
      let written = timeout.map_or_else(|| "never".to_owned(), |seconds| seconds.to_string());
      assert_eq!(
        ({
          let Ok(explicit_value) = Delay::stored(&written);
          explicit_value
        }),
        Some(delay)
      );
    }
  }

  #[test]
  fn an_explicit_never_overrides_the_general_delay_in_the_supplied_store() {
    let mut settings = Settings::default();
    let general = Delay::default();
    let Ok(()) = Action::Blank
      .choose(Profile::General, general)
      .run(&mut settings);
    assert_eq!(
      Action::Blank.delay(Profile::OnBattery).run(&mut settings),
      Ok(general)
    );

    let Ok(()) = Action::Blank
      .choose(Profile::OnBattery, Delay::NEVER)
      .run(&mut settings);
    assert_eq!(
      Action::Blank.delay(Profile::OnBattery).run(&mut settings),
      Ok(Delay::NEVER)
    );
    assert_eq!(
      Action::Blank.delay(Profile::PluggedIn).run(&mut settings),
      Ok(general)
    );
  }
}
