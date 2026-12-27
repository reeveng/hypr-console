//! Durations, clock observations and local calendar dates.

#![no_std]
#![forbid(unsafe_code)]

mod duration;

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;
pub use duration::{Duration, DurationArithmetic, ElapsedTime, WithinLimitsDuration};

pub trait MonotonicClock {
  type Instant;

  fn now(&self) -> Result<Self::Instant, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn monotonic_time<'dependency, TimeSource: MonotonicClock + ?Sized>()
-> impl Effect<TimeSource::Instant, Never, &'dependency TimeSource> {
  |clock: &mut &'dependency TimeSource| clock.now()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
  pub year: i32,
  pub month: i32,
  pub day: i32,
}

impl Date {
  pub fn from_words(text: &str) -> Result<Option<Self>, Never> {
    let mut words = text.split_whitespace();
    let (written_year, written_month, written_day) =
      match (words.next(), words.next(), words.next()) {
        (Some(year), Some(month), Some(day)) => (year, month, day),
        (None, _, _) | (_, None, _) | (_, _, None) => return Ok(None),
      };

    Ok(
      match (
        written_year.parse(),
        written_month.parse(),
        written_day.parse(),
      ) {
        (Ok(year), Ok(month), Ok(day)) => Some(Self { year, month, day }),
        (Err(_invalid_number), _, _)
        | (_, Err(_invalid_number), _)
        | (_, _, Err(_invalid_number)) => None,
      },
    )
  }
}
