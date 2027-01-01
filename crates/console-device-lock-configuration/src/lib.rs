//! Preferences shared by the lock screen, idle service and Settings.
//!
//! A saved pattern or a selected password or fingerprint enables locking by
//! default. An unreadable pattern must never be treated as an absent one.
//! An explicit choice takes precedence, so a pattern can be used for login alone.
//! `LockSettings` resolves the lock and preferred method from one snapshot.

use console_core_never::Never;
use console_core_schema::{Choices, Equivalence, Schema, Sentinel};
use console_core_words::Words;
use console_device_preferences::{Preference, Store};
use console_operating_system_atomic_writes::Effect;

pub mod idle;
mod preferences;

pub use preferences::{LocalPreferences, Preferences};

pub const LOCK_SERVICE: &str = "console-lock.service";

pub const SETTING: &str = "lock-screen";
const METHOD_SETTING: &str = "lock-screen-method";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Words)]
#[schema(key)]
pub enum Method {
  #[default]
  #[words(key = "pattern", label = "Pattern")]
  Pattern,
  #[words(key = "fingerprint", label = "Fingerprint")]
  Fingerprint,
  #[words(key = "password", label = "Password")]
  Password,
}

impl Method {
  pub const ALL: [Self; 3] = [Self::Fingerprint, Self::Pattern, Self::Password];

  pub fn choices() -> Result<impl Iterator<Item = Option<Self>> + Clone, Never> {
    Ok(core::iter::once(None).chain(Self::ALL.into_iter().map(Some)))
  }

  pub fn opening(
    preferred: Option<Self>,
    mut available: impl Iterator<Item = Self>,
  ) -> Result<Option<Self>, Never> {
    let first = available.next();
    let wanted = match preferred {
      Some(method) => method,
      None => return Ok(first),
    };

    for method in first.into_iter().chain(available) {
      match Self::SCHEMA.equivalence_of_valid(&method, &wanted) {
        Ok(Equivalence::Equal) => return Ok(Some(method)),
        Ok(Equivalence::Different) => {}
      }
    }

    Ok(first)
  }
}

pub const METHOD: Preference<Sentinel<Choices<Method>>> = Preference {
  key: METHOD_SETTING,
  schema: Sentinel {
    schema: Method::SCHEMA,
    none: "automatic",
  },
  fallback: None,
};

pub const LOCK: Preference<Choices<LockScreen>> = Preference {
  key: SETTING,
  schema: LockScreen::SCHEMA,
  fallback: LockScreen::On,
};

#[must_use = "read the selected unlock method"]
pub fn preferred<Dependency: Store>() -> impl Effect<Option<Method>, Never, Dependency> {
  METHOD.current()
}

#[must_use = "save the selected unlock method"]
pub fn prefer<Dependency: Store>(method: Option<Method>) -> impl Effect<(), Never, Dependency> {
  METHOD.choose(method)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(key)]
pub enum LockScreen {
  #[words(key = "on")]
  On,
  #[words(key = "off")]
  Off,
}

impl LockScreen {
  pub fn flipped(self) -> Result<LockScreen, Never> {
    Ok(match self {
      LockScreen::On => LockScreen::Off,
      LockScreen::Off => LockScreen::On,
    })
  }
}

pub fn read(setting: Option<&str>) -> Result<LockScreen, Never> {
  LOCK.read(setting)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternState {
  Present,
  Absent,
  Invalid,
}

impl PatternState {
  fn default_lock(self, method: Option<Method>) -> Result<LockScreen, Never> {
    match self {
      Self::Present | Self::Invalid => Ok(LOCK.fallback),
      Self::Absent => match method {
        None | Some(Method::Pattern) => Ok(LockScreen::Off),
        Some(Method::Password | Method::Fingerprint) => Ok(LOCK.fallback),
      },
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockSettings {
  pub lock: LockScreen,
  pub preferred: Option<Method>,
}

impl LockSettings {
  pub fn resolve(
    profile: &console_device_preferences::Profile,
    pattern: PatternState,
  ) -> Result<Self, Never> {
    let Ok(preferred) = METHOD.resolve(profile);
    let Ok(told) = profile.value(LOCK.key);
    let Ok(lock) = configured(told, pattern, preferred);
    Ok(Self { lock, preferred })
  }

  #[must_use = "read the lock and preferred method from one snapshot"]
  pub fn read<Dependency: Store>(pattern: PatternState) -> impl Effect<Self, Never, Dependency> {
    move |settings: &mut Dependency| {
      let Ok(profile) = console_device_preferences::snapshot().run(settings);
      Self::resolve(&profile, pattern)
    }
  }
}

fn configured(
  setting: Option<&str>,
  pattern: PatternState,
  method: Option<Method>,
) -> Result<LockScreen, Never> {
  match setting {
    Some(value) => read(Some(value)),
    None => pattern.default_lock(method),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose<Dependency: Store>(chosen: LockScreen) -> impl Effect<(), Never, Dependency> {
  LOCK.choose(chosen)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn automatic_precedes_the_methods_in_opening_order() {
    let Ok(mut choices) = Method::choices();
    assert_eq!(choices.next(), Some(None));
    assert_eq!(choices.collect::<Vec<_>>(), Method::ALL.map(Some));
  }

  #[test]
  fn opening_uses_the_preference_only_when_offered() {
    let all = Method::ALL.into_iter();
    assert_eq!(
      Method::opening(None, all.clone()),
      Ok(Some(Method::Fingerprint))
    );
    assert_eq!(
      Method::opening(Some(Method::Password), all.clone()),
      Ok(Some(Method::Password))
    );
    assert_eq!(
      Method::opening(Some(Method::Password), all.take(2)),
      Ok(Some(Method::Fingerprint))
    );
    assert_eq!(
      Method::opening(Some(Method::Password), [].into_iter()),
      Ok(None)
    );
  }

  #[test]
  fn automatic_method_and_absent_lock_are_distinct_from_explicit_choices() {
    use console_core_schema::{Codec, laws};
    assert_eq!(METHOD.schema.decode("automatic"), Ok(None));

    for method in Method::ALL {
      assert_eq!(laws::round_trip(&METHOD.schema, &Some(method)), Ok(()));
    }

    let Ok(profile) =
      console_device_preferences::Profile::from_text("lock-screen-method=password");
    assert_eq!(
      LockSettings::resolve(&profile, PatternState::Absent),
      Ok(LockSettings {
        lock: LockScreen::On,
        preferred: Some(Method::Password),
      })
    );
    let Ok(automatic) =
      console_device_preferences::Profile::from_text("lock-screen-method=automatic");
    assert_eq!(
      LockSettings::resolve(&automatic, PatternState::Absent),
      Ok(LockSettings {
        lock: LockScreen::Off,
        preferred: None,
      })
    );
  }

  #[test]
  fn alternate_unlock_methods_can_enable_locking_without_a_pattern() {
    let absent = PatternState::Absent;
    assert_eq!(configured(None, absent, None), Ok(LockScreen::Off));
    assert_eq!(
      configured(None, absent, Some(Method::Pattern)),
      Ok(LockScreen::Off)
    );
    assert_eq!(
      configured(None, absent, Some(Method::Password)),
      Ok(LockScreen::On)
    );
    assert_eq!(
      configured(None, absent, Some(Method::Fingerprint)),
      Ok(LockScreen::On)
    );
    assert_eq!(
      configured(Some("off"), absent, Some(Method::Fingerprint)),
      Ok(LockScreen::Off)
    );
  }

  #[test]
  fn a_saved_or_unreadable_pattern_enables_locking_unless_it_is_turned_off() {
    for pattern in [PatternState::Present, PatternState::Invalid] {
      assert_eq!(configured(None, pattern, None), Ok(LockScreen::On));
      assert_eq!(configured(Some("off"), pattern, None), Ok(LockScreen::Off));
    }
  }

  #[test]
  fn nothing_chosen_locks_as_a_pattern_was_chosen_to() {
    assert_eq!(read(None), Ok(LockScreen::On));
  }

  #[test]
  fn off_is_off_and_a_word_that_is_neither_still_locks() {
    assert_eq!(read(Some("off")), Ok(LockScreen::Off));
    assert_eq!(read(Some("on")), Ok(LockScreen::On));
    assert_eq!(read(Some("no")), Ok(LockScreen::On));
  }
}
