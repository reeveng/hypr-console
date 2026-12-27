//! When the card gets out of the way, and what brings it back.
//!
//! A film is watched, not operated. What is written under it -- the name and
//! the size, the bar saying how far along it is, the presses that start and
//! stop it -- is there to be used and then to be gone, which is what everything
//! else that plays a film does: the controls come up under a hand and leave
//! again when the hand does.
//!
//! Nothing here reads a clock. What is handed in is how long it has been since
//! the last press, so the whole of this can be asked about without anyone
//! waiting for it.

use console_core_time::Duration;
use std::cmp::Ordering;

use console_core_never::Never;

pub const QUIET: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
  Yes,
  No,
}

pub fn awake(since: Duration) -> Result<Wake, Never> {
  Ok(match since.cmp(&QUIET) {
    Ordering::Less => Wake::Yes,
    Ordering::Equal | Ordering::Greater => Wake::No,
  })
}

#[cfg(test)]
mod tests {
  use console_core_time::DurationArithmetic;
  use console_core_time::Duration;

  use super::{QUIET, Wake, awake};

  #[test]
  fn a_card_just_pressed_is_awake() {
    assert_eq!(awake(Duration::ZERO), Ok(Wake::Yes));
    assert_eq!(
      awake(QUIET.within_limits_subtract(Duration::from_millis(1))),
      Ok(Wake::Yes)
    );
  }

  #[test]
  fn a_card_no_one_has_touched_is_only_the_picture() {
    assert_eq!(awake(QUIET), Ok(Wake::No));
    assert_eq!(awake(Duration::from_secs(600)), Ok(Wake::No));
  }

  #[test]
  fn the_quiet_is_longer_than_the_tick_that_would_end_it() {
    assert!(QUIET >= Duration::from_secs(2));
  }
}
