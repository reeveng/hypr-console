//! Inactivity preferences shared by Settings and the idle service.
//! One snapshot determines the suspend choice and at most one timer per
//! action and power profile.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_battery::PowerSource;
use console_core_never::Never;
use console_core_schema::{Choices, Schema, Sentinel, Transform, Unsigned};
use console_core_words::Words;
use console_device_preferences::{Preference, Store};
use console_operating_system_atomic_writes::Effect;

use crate::{LockScreen, LockSettings, PatternState};

pub const SERVICE: &str = "console-idle.service";
pub const SUSPEND_LOCK: Preference<Choices<LockScreen>> = Preference {
  key: "lock-screen-on-suspend",
  schema: LockScreen::SCHEMA,
  fallback: LockScreen::On,
};

pub type DelaySchema = Transform<Sentinel<Unsigned>, Delay, Never>;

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
  pub const SCHEMA: DelaySchema = Transform {
    schema: Sentinel {
      schema: Unsigned(1..=Self::MAX_SECONDS),
      none: "never",
    },
    forward: |seconds| Ok(Self(seconds)),
    backward: |delay| delay.seconds(),
  };
  pub const PRESETS: [(Self, &'static str); 6] = [
    (Self(Some(30)), "30 seconds"),
    (Self(Some(60)), "1 minute"),
    (Self(Some(120)), "2 minutes"),
    (Self(Some(300)), "5 minutes"),
    (Self(Some(600)), "10 minutes"),
    (Self::NEVER, "Never"),
  ];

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
    let delay = Self(Some(seconds));
    Self::SCHEMA.check(&delay).map_err(|_| InvalidDelay)?;
    Ok(delay)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
#[schema(word)]
pub enum Profile {
  #[words(word = "general", title = "Inactivity")]
  General,
  #[words(word = "on-battery", title = "On Battery")]
  OnBattery,
  #[words(word = "plugged-in", title = "Plugged In")]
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
  fn key(
    self,
    (general, battery, plugged): (&'static str, &'static str, &'static str),
  ) -> Result<&'static str, Never> {
    Ok(match self {
      Self::General => general,
      Self::OnBattery => battery,
      Self::PluggedIn => plugged,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn on_suspend<Dependency: Store>() -> impl Effect<LockScreen, Never, Dependency> {
  SUSPEND_LOCK.current()
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose_on_suspend<Dependency: Store>(
  chosen: LockScreen,
) -> impl Effect<(), Never, Dependency> {
  SUSPEND_LOCK.choose(chosen)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
#[schema(word)]
pub enum Action {
  #[words(
    word = "dim",
    general = "screen-dim-idle-delay",
    battery = "screen-dim-idle-delay-on-battery",
    plugged = "screen-dim-idle-delay-plugged-in",
    preset = "Dim Displays After Inactivity",
    custom = "Custom Dim Delay…",
    prompt = "Dim delay (e.g. 90s, 15m, 2h)"
  )]
  Dim,
  #[words(
    word = "blank",
    general = "screen-blank-idle-delay",
    battery = "screen-blank-idle-delay-on-battery",
    plugged = "screen-blank-idle-delay-plugged-in",
    preset = "Turn Displays Off After Inactivity",
    custom = "Custom Display Off Delay…",
    prompt = "Display off delay (e.g. 90s, 15m, 2h)"
  )]
  Blank,
  #[words(
    word = "lock",
    general = "lock-screen-idle-delay",
    battery = "lock-screen-idle-delay-on-battery",
    plugged = "lock-screen-idle-delay-plugged-in",
    preset = "Lock After Inactivity",
    custom = "Custom Lock Delay…",
    prompt = "Lock delay (e.g. 90s, 15m, 2h)"
  )]
  Lock,
  #[words(
    word = "suspend",
    general = "system-suspend-idle-delay",
    battery = "system-suspend-idle-delay-on-battery",
    plugged = "system-suspend-idle-delay-plugged-in",
    preset = "Suspend After Inactivity",
    custom = "Custom Suspend Delay…",
    prompt = "Suspend delay (e.g. 90s, 15m, 2h)"
  )]
  Suspend,
}

impl Action {
  pub fn preference(self, profile: Profile) -> Result<Preference<DelaySchema>, Never> {
    let Ok(general) = self.general();
    let Ok(battery) = self.battery();
    let Ok(plugged) = self.plugged();
    let Ok(key) = profile.key((general, battery, plugged));
    let Ok(fallback) = self.default_delay();
    Ok(Preference {
      key,
      fallback,
      schema: Delay::SCHEMA,
    })
  }

  pub fn resolve(
    self,
    profile: Profile,
    snapshot: &console_device_preferences::Profile,
  ) -> Result<Delay, Never> {
    let Ok(general) = self.preference(Profile::General);
    let Ok(fallback) = general.resolve(snapshot);

    match profile {
      Profile::General => Ok(fallback),
      Profile::OnBattery | Profile::PluggedIn => {
        let Ok(mut preferred) = self.preference(profile);
        preferred.fallback = fallback;
        preferred.resolve(snapshot)
      }
    }
  }

  #[must_use = "read the profile and general delay from the same snapshot"]
  pub fn delay<Dependency: Store>(
    self,
    profile: Profile,
  ) -> impl Effect<Delay, Never, Dependency> {
    move |settings: &mut Dependency| {
      let Ok(snapshot) = console_device_preferences::snapshot().run(settings);
      self.resolve(profile, &snapshot)
    }
  }

  fn default_delay(self) -> Result<Delay, Never> {
    Ok(match self {
      Self::Dim => Delay(Some(120)),
      Self::Blank | Self::Lock => Delay::default(),
      Self::Suspend => Delay(Some(600)),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn choose<Dependency: Store>(
    self,
    profile: Profile,
    delay: Delay,
  ) -> impl Effect<(), Never, Dependency> {
    move |settings: &mut Dependency| {
      let Ok(preference) = self.preference(profile);
      preference.choose(delay).run(settings)
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timer {
  pub action: Action,
  pub profile: Profile,
}

pub struct Configuration {
  timers: Vec<(Timer, u32)>,
  pub suspend_lock: LockScreen,
}

impl Configuration {
  #[must_use = "read the idle preferences from the supplied store"]
  pub fn read<Dependency: Store>(pattern: PatternState) -> impl Effect<Self, Never, Dependency> {
    move |settings: &mut Dependency| {
      let Ok(snapshot) = console_device_preferences::snapshot().run(settings);
      Self::resolve(&snapshot, pattern)
    }
  }

  pub fn timers(&self) -> Result<&[(Timer, u32)], Never> {
    Ok(&self.timers)
  }

  fn resolve(
    snapshot: &console_device_preferences::Profile,
    pattern: PatternState,
  ) -> Result<Self, Never> {
    let Ok(settings) = LockSettings::resolve(snapshot, pattern);
    let mut timers = Vec::new();

    for &profile in Profile::VARIANTS {
      'action: for &action in Action::VARIANTS {
        match (action, settings.lock) {
          (Action::Lock, LockScreen::Off) => continue 'action,
          (Action::Dim | Action::Blank | Action::Suspend, LockScreen::On | LockScreen::Off)
          | (Action::Lock, LockScreen::On) => {}
        }

        let Ok(delay) = action.resolve(profile, snapshot);
        let Ok(millis) = delay.milliseconds();
        timers.extend(millis.map(|ms| (Timer { action, profile }, ms)));
      }
    }

    let Ok(suspend_lock) = Self::suspend_policy(settings.lock, snapshot);
    Ok(Self {
      timers,
      suspend_lock,
    })
  }

  fn suspend_policy(
    available: LockScreen,
    snapshot: &console_device_preferences::Profile,
  ) -> Result<LockScreen, Never> {
    match available {
      LockScreen::On => SUSPEND_LOCK.resolve(snapshot),
      LockScreen::Off => Ok(LockScreen::Off),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_schema::SentinelError::Inner;
  use console_core_schema::{Codec, Conversion, InvalidInteger};
  use console_device_preferences::Setting;
  use std::path::{Path, PathBuf};

  #[derive(Default)]
  struct Settings {
    text: String,
    reads: u32,
  }

  impl Store for Settings {
    fn path(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("/defaults")))
    }

    fn read(&mut self, _at: &Path) -> Result<String, console_device_preferences::Unread> {
      self.reads = self.reads.within_limits_add(1);
      Ok(self.text.clone())
    }

    fn set(&mut self, _at: &Path, setting: Setting<'_>) -> Result<(), Never> {
      let Ok(updated) = console_device_preferences::with_setting(&self.text, setting);
      self.text = updated;

      Ok(())
    }
  }

  fn lock_timers(config: &Configuration) -> Result<Vec<(Profile, u32)>, Never> {
    let Ok(timers) = config.timers();
    Ok(
      timers
        .iter()
        .flat_map(|(timer, millis)| match timer.action {
          Action::Lock => Some((timer.profile, *millis)),
          Action::Dim | Action::Blank | Action::Suspend => None,
        })
        .collect(),
    )
  }

  #[test]
  fn an_unreadable_pattern_keeps_idle_and_suspend_locking_enabled() {
    let mut defaults = Settings::default();
    let Ok(settings) = LockSettings::read(PatternState::Invalid).run(&mut defaults);
    assert_eq!(defaults.reads, 1);
    assert_eq!(settings.lock, LockScreen::On);
    assert_eq!(settings.preferred, None);

    let Ok(config) = Configuration::read(PatternState::Invalid).run(&mut defaults);
    assert_eq!(defaults.reads, 2);
    assert_eq!(config.suspend_lock, LockScreen::On);
    let Ok(locks) = lock_timers(&config);
    assert_eq!(
      locks,
      [
        (Profile::General, 300_000),
        (Profile::OnBattery, 300_000),
        (Profile::PluggedIn, 300_000),
      ]
    );
  }

  #[test]
  fn disabling_the_lock_preserves_every_other_timer() {
    let mut defaults = Settings::default();
    let Ok(enabled) = Configuration::read(PatternState::Present).run(&mut defaults);
    assert_eq!(enabled.suspend_lock, LockScreen::On);

    let Ok(()) = crate::choose(LockScreen::Off).run(&mut defaults);
    let Ok(disabled) = Configuration::read(PatternState::Present).run(&mut defaults);
    assert_eq!(disabled.suspend_lock, LockScreen::Off);
    let Ok(timers) = disabled.timers();
    let expected: Vec<_> = Profile::VARIANTS
      .iter()
      .flat_map(|&profile| {
        [
          (Action::Dim, 120_000),
          (Action::Blank, 300_000),
          (Action::Suspend, 600_000),
        ]
        .map(|(action, millis)| (Timer { action, profile }, millis))
      })
      .collect();
    assert_eq!(timers, expected);
  }

  #[test]
  fn suspend_and_each_idle_lock_delay_are_independent() {
    let mut settings = Settings {
      text: "lock-screen-method=password\n\
       lock-screen-on-suspend=off\n\
       lock-screen-idle-delay=45\n\
       lock-screen-idle-delay-on-battery=never"
        .to_owned(),
      ..Settings::default()
    };
    let Ok(config) = Configuration::read(PatternState::Absent).run(&mut settings);
    assert_eq!(config.suspend_lock, LockScreen::Off);
    let Ok(locks) = lock_timers(&config);
    assert_eq!(
      locks,
      [(Profile::General, 45_000), (Profile::PluggedIn, 45_000)]
    );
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
      let Ok(seconds) = delay.seconds();
      let written = seconds.map_or_else(|| "never".to_owned(), |value| value.to_string());
      assert_eq!(Delay::SCHEMA.decode(&written), Ok(delay));
      assert_eq!(
        console_core_schema::laws::round_trip(&Delay::SCHEMA, &delay),
        Ok(())
      );
    }
  }

  #[test]
  fn invalid_overrides_inherit_general_without_turning_off_timers() {
    let Ok(settings) = console_device_preferences::Profile::from_text(
      "screen-dim-idle-delay=40\nscreen-dim-idle-delay-on-battery=0",
    );
    assert_eq!(
      Action::Dim.resolve(Profile::OnBattery, &settings),
      Ok(Delay(Some(40)))
    );
    assert_eq!(
      Delay::SCHEMA.decode("4294968"),
      Err(Conversion::Source(Inner(InvalidInteger::OutOfRange)))
    );
    assert_eq!(
      Delay::SCHEMA.decode("2h"),
      Err(Conversion::Source(Inner(InvalidInteger::Syntax)))
    );
    assert_eq!(
      Delay::SCHEMA.encode(&Delay(Some(0))),
      Err(Conversion::Source(Inner(InvalidInteger::OutOfRange)))
    );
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
