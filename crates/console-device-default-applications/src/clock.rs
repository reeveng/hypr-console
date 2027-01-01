//! Whether the hour on the bar is written 14:30 or 2:30 pm.
//!
//! Here rather than in the panel that offers it or the bar that draws it,
//! because both of them need the same answer and neither has any business
//! depending on the other. It is a thing someone chose, and this is where the
//! things someone chose are kept.
//!
//! The shape is a strftime line rather than a name for a shape, because `date`
//! is what turns it into words and that is the only vocabulary it has. NoOne
//! composes one of these at a call site: there are two, they are both here,
//! and `says` is what a person is offered instead -- the hour itself, written
//! both ways, which is the only thing anyone actually wants to compare.

use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_core_schema::Choices;
use console_core_words::Words;
pub use console_device_preferences::LocalDefaults;
use console_device_preferences::{Preference, Store};

pub const SETTING: &str = "clock";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(key)]
pub enum Clock {
  #[words(key = "24", says = "14:30", shape = "%a %d %b  %H:%M")]
  TwentyFour,
  #[words(key = "12", says = "2:30 pm", shape = "%a %d %b  %-I:%M %P")]
  Twelve,
}

pub const FORMAT: Choices<Clock> = Clock::SCHEMA;

pub const CLOCK: Preference<Choices<Clock>> = Preference {
  key: SETTING,
  fallback: Clock::TwentyFour,
  schema: FORMAT,
};

pub fn read(said: &str) -> Result<Clock, Never> {
  CLOCK.read(Some(said.trim()))
}

#[must_use = "read the clock format"]
pub fn clock<SettingsStore: Store>() -> impl Effect<Clock, Never, SettingsStore> {
  CLOCK.current()
}

#[must_use = "save the clock format"]
pub fn choose<SettingsStore: Store>(clock: Clock) -> impl Effect<(), Never, SettingsStore> {
  CLOCK.choose(clock)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_two_ways_of_writing_the_hour_are_two_different_readings() {
    let Ok(long) = Clock::TwentyFour.shape();
    let Ok(short) = Clock::Twelve.shape();

    assert_ne!(long, short);
    assert!(
      long.contains("%H"),
      "{long} is not the twenty-four hour clock"
    );
    assert!(
      short.contains("%P"),
      "{short} does not say which half of the day it is"
    );
  }

  #[test]
  fn a_machine_no_one_has_told_writes_the_hour_the_way_this_one_always_has() {
    assert_eq!(read(""), Ok(Clock::TwentyFour));
    assert_eq!(read("nonsense"), Ok(Clock::TwentyFour));
    assert_eq!(read("12"), Ok(Clock::Twelve));
    assert_eq!(read(" 12\n"), Ok(Clock::Twelve));
  }

  #[test]
  fn both_readings_use_their_declared_keys() {
    for clock in Clock::VARIANTS {
      assert_eq!(
        console_core_schema::laws::round_trip(&FORMAT, clock),
        Ok(())
      );
      let Ok(key) = clock.key();
      assert_eq!(read(key), Ok(*clock));
    }
  }

  #[test]
  fn the_two_readings_a_person_is_offered_are_the_same_moment() {
    let Ok(long) = Clock::TwentyFour.says();
    let Ok(short) = Clock::Twelve.says();

    assert_eq!(long, "14:30");
    assert_eq!(short, "2:30 pm");
  }
}
