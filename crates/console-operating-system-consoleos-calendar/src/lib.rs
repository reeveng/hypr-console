//! Gregorian calendar in UTC for the native session. Week starts on Monday.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
use alloc::{format, string::String};
pub use console_operating_system_calendar::{Calendar, Date, Grid, Month, OutOfRange};
use console_operating_system_wall_clock::{UnixTime, WallClock};

pub struct Utc<M>(pub M);

impl<M: WallClock> Calendar for Utc<M> {
  type Error = OutOfRange;

  fn today(&self) -> Result<Date, OutOfRange> {
    let Ok(now) = self.0.now();
    match now {
      UnixTime::SinceEpoch(duration) => {
        console_operating_system_calendar::since_epoch(duration.as_secs())
      }
      UnixTime::BeforeEpoch(_) => Err(OutOfRange),
    }
  }

  fn grid(&self, at: Month) -> Result<Grid, OutOfRange> {
    at.gregorian(
      format!("{:04}-{:02}", at.year, at.number),
      ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(String::from),
      0,
    )
  }
}
