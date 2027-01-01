//! Lock screen pattern verification and idle service.
//!
//! **The greeter, answered here instead of by the login window.** The dots, the
//! cursor, a finger drawn across them and what the screen says after a refusal
//! are all `console_login_greeter::greeting`, so the lock is the same ring in
//! the same place a person drew at login. What differs is who is asked: the
//! greeter hands its letters to a window running as root, because before a
//! login nothing else may read the hash; after one the hash is the person's
//! own file, and the session that is locked is theirs.
//!
//! **A lock does not open a terminal.** The greeter can ask the window for
//! one, because the way in is where a broken desktop is mended. Over a locked
//! session that would be the way round the lock.

use console_core_never::Never;
use console_login_window::protocol::{FromGreeter, ToGreeter};
use console_login_window::stored_pattern::{Hash, PatternAttempts};

pub mod idle;

pub const PATTERN_UNAVAILABLE: &str =
  "The saved pattern cannot be read. Choose another unlock method.";

pub fn respond(
  said: &FromGreeter,
  hash: Option<&Hash>,
  attempts: &mut PatternAttempts,
  now: console_operating_system_waiting::clock::Instant,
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
  fn the_pattern_that_was_chosen_unlocks() -> Result<(), Box<dyn std::error::Error>> {
    let aec = stored_pattern::hashed("aec")?;
    let Ok(answer) = respond(
      &FromGreeter::Login("aec".to_string()),
      Some(&aec),
      &mut PatternAttempts::default(),
      {
        let Ok(now) =
          console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
          console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
          console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
