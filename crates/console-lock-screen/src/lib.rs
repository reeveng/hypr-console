//! What the lock screen decides: whether there is anything to lock with, and
//! what a drawn pattern is answered with.
//!
//! **The greeter, answered here instead of by the login window.** The dots, the
//! cursor, a finger drawn across them and what the screen says after a refusal
//! are all `console_login_greeter::greeting`, so the lock is the same ring in
//! the same place a person drew at login. What differs is who is asked: the
//! greeter hands its letters to a window running as root, because before a
//! login nothing else may read the hash; after one the hash is the person's
//! own file, and the session that is locked is theirs.
//!
//! A saved pattern or a selected password or fingerprint method enables the
//! lock by default. The lock checks which methods are ready before taking it.
//!
//! **A pattern can be kept for login alone.** [`LockScreen`] is the choice in
//! the settings. `Off` keeps the pattern at the way
//! in and lets the desktop wake as it did before there was a lock. The word is
//! spelled here and read by both ends -- the lock asks it before it locks, the
//! settings before they draw the row -- so the two cannot disagree about
//! what `off` means.
//!
//! **A lock does not open a terminal.** The greeter can ask the window for
//! one, because the way in is where a broken desktop is mended. Over a locked
//! session that would be the way round the lock.

use console_core_atomic_writes::Effect;
use console_core_never::Never;
use console_core_schema::{Choices, Sentinel};
use console_core_words::Words;
use console_defaults::{Preference, Store};
use console_login_window::protocol::{FromGreeter, ToGreeter};
use console_login_window::stored_pattern::{
  self, Hash, PatternAttempts, PatternStoreError, StoredPattern,
};

pub mod controls;
pub mod idle;
mod preferences;

pub use preferences::{LocalPreferences, Preferences};

pub const LOCK_SERVICE: &str = "console-lock.service";

pub const PATTERN_UNAVAILABLE: &str =
  "The saved pattern cannot be read. Choose another unlock method.";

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

pub fn from_snapshot(
  profile: &console_defaults::Profile,
  pattern: &Result<StoredPattern, PatternStoreError>,
) -> Result<LockScreen, Never> {
  let Ok(method) = METHOD.resolve(profile);
  let Ok(told) = profile.value(LOCK.key);
  configured(told, pattern, method)
}

#[must_use = "this effect does nothing until it is run"]
pub fn current<Dependency: Preferences>() -> impl Effect<LockScreen, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(pattern) = session_pattern().run(services);
    let Ok(profile) = console_defaults::snapshot().run(services);
    from_snapshot(&profile, &pattern)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn session_pattern<Dependency: Preferences>()
-> impl Effect<Result<StoredPattern, PatternStoreError>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(home) = console_core_places::home().run(services.places());

    Ok(match home {
      Some(directory) => stored_pattern::stored(&directory).run(services.files()),
      None => Ok(StoredPattern::Absent),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn for_method<Dependency: Store>(
  pattern: &Result<StoredPattern, PatternStoreError>,
  method: Option<Method>,
) -> impl Effect<LockScreen, Never, Dependency> {
  move |settings: &mut Dependency| {
    let Ok(told) = console_defaults::setting(SETTING).run(settings);

    configured(told.as_deref(), pattern, method)
  }
}

fn configured(
  setting: Option<&str>,
  pattern: &Result<StoredPattern, PatternStoreError>,
  method: Option<Method>,
) -> Result<LockScreen, Never> {
  match (setting, pattern, method) {
    (None, Ok(StoredPattern::Absent), None | Some(Method::Pattern)) => Ok(LockScreen::Off),
    (value, _, _) => read(value),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose<Dependency: Store>(chosen: LockScreen) -> impl Effect<(), Never, Dependency> {
  LOCK.choose(chosen)
}

pub fn respond(
  said: &FromGreeter,
  hash: Option<&Hash>,
  attempts: &mut PatternAttempts,
  now: console_waiting::clock::Instant,
) -> Result<Option<ToGreeter>, Never> {
  Ok(match said {
    FromGreeter::Login(letters) => {
      let Ok(reply) = match hash {
        Some(hash_2) => attempts.check(letters, hash_2, now),
        None => Ok(ToGreeter::Message(PATTERN_UNAVAILABLE.to_owned())),
      };
      Some(reply)
    }
    FromGreeter::Ready | FromGreeter::Fingerprint | FromGreeter::Terminal => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_login_window::stored_pattern::{self, NOT_THE_PATTERN};

  #[test]
  fn automatic_method_and_absent_lock_are_distinct_from_explicit_choices() {
    use console_core_schema::{Codec, laws};
    assert_eq!(METHOD.schema.decode("automatic"), Ok(None));

    for method in Method::ALL {
      assert_eq!(laws::round_trip(&METHOD.schema, &Some(method)), Ok(()));
    }

    let Ok(profile) = console_defaults::Profile::from_text("lock-screen-method=password");
    assert_eq!(
      from_snapshot(&profile, &Ok(StoredPattern::Absent)),
      Ok(LockScreen::On)
    );
    let Ok(automatic) = console_defaults::Profile::from_text("lock-screen-method=automatic");
    assert_eq!(
      from_snapshot(&automatic, &Ok(StoredPattern::Absent)),
      Ok(LockScreen::Off)
    );
  }

  #[test]
  fn alternate_unlock_methods_can_enable_locking_without_a_pattern() {
    let absent = Ok(StoredPattern::Absent);
    assert_eq!(configured(None, &absent, None), Ok(LockScreen::Off));
    assert_eq!(
      configured(None, &absent, Some(Method::Pattern)),
      Ok(LockScreen::Off)
    );
    assert_eq!(
      configured(None, &absent, Some(Method::Password)),
      Ok(LockScreen::On)
    );
    assert_eq!(
      configured(None, &absent, Some(Method::Fingerprint)),
      Ok(LockScreen::On)
    );
    assert_eq!(
      configured(Some("off"), &absent, Some(Method::Fingerprint)),
      Ok(LockScreen::Off)
    );
  }

  #[test]
  fn a_saved_pattern_enables_locking_unless_it_is_turned_off()
  -> Result<(), Box<dyn std::error::Error>> {
    let chosen = stored_pattern::hashed("aec")?;
    let pattern = Ok(StoredPattern::Hash(chosen));
    assert_eq!(configured(None, &pattern, None), Ok(LockScreen::On));
    assert_eq!(configured(Some("off"), &pattern, None), Ok(LockScreen::Off));

    Ok(())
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

  #[test]
  fn the_pattern_that_was_chosen_unlocks() -> Result<(), Box<dyn std::error::Error>> {
    let aec = stored_pattern::hashed("aec")?;
    let Ok(answer) = respond(
      &FromGreeter::Login("aec".to_string()),
      Some(&aec),
      &mut PatternAttempts::default(),
      {
        let Ok(now) =
          console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
        now
      },
    );

    assert_eq!(answer, Some(ToGreeter::Welcome));

    Ok(())
  }

  #[test]
  fn any_other_pattern_is_refused_in_the_login_window_s_words()
  -> Result<(), Box<dyn std::error::Error>> {
    let aec = stored_pattern::hashed("aec")?;
    let Ok(answer) = respond(
      &FromGreeter::Login("ace".to_string()),
      Some(&aec),
      &mut PatternAttempts::default(),
      {
        let Ok(now) =
          console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
        now
      },
    );

    assert_eq!(answer, Some(ToGreeter::Failed(NOT_THE_PATTERN.to_string())));

    Ok(())
  }

  #[test]
  fn an_unreadable_pattern_cannot_unlock_the_session() {
    let Ok(answer) = respond(
      &FromGreeter::Login("abcd".to_owned()),
      None,
      &mut PatternAttempts::default(),
      {
        let Ok(now) =
          console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
        now
      },
    );

    assert_eq!(
      answer,
      Some(ToGreeter::Message(PATTERN_UNAVAILABLE.to_owned()))
    );
  }

  #[test]
  fn only_login_attempts_get_a_pattern_response() -> Result<(), Box<dyn std::error::Error>> {
    let aec = stored_pattern::hashed("aec")?;
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let mut attempts = PatternAttempts::default();

    for message in [
      FromGreeter::Ready,
      FromGreeter::Fingerprint,
      FromGreeter::Terminal,
    ] {
      assert_eq!(respond(&message, Some(&aec), &mut attempts, now), Ok(None));
    }

    Ok(())
  }
}
