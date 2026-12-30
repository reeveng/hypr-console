//! Select the next supplied civil minute matching a recurring schedule.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_date_time::LocalTime;
use console_core_state_machine::{Never, portable::Effect};

#[doc = "Match an optional month, day, hour and minute. The calendar provider"]
#[doc = "resolves time zones, missing minutes and repeated minutes before this step."]
pub struct Schedule {
  pub month: Option<u8>,
  pub day: Option<u8>,
  pub hour: Option<u8>,
  pub minute: Option<u8>,
}

impl Schedule {
  #[doc = "Consume at most one caller-supplied window, in chronological order."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn next<I: Iterator<Item = LocalTime>>(
    &self,
    limit: u32,
  ) -> impl Effect<Option<LocalTime>, Never, I> {
    move |minutes: &mut I| {
      Ok((0..limit).zip(minutes).map(|(_, time)| time).find(|time| {
        let seconds = time.since_midnight.as_secs();
        [
          self.month.is_none_or(|m| i32::from(m) == time.date.month),
          self.day.is_none_or(|d| i32::from(d) == time.date.day),
          self
            .hour
            .is_none_or(|h| Some(u64::from(h)) == seconds.checked_div(3600)),
          self.minute.is_none_or(|m| {
            Some(u64::from(m))
              == seconds
                .checked_div(60)
                .and_then(|total| total.checked_rem(60))
          }),
        ]
        .into_iter()
        .all(core::convert::identity)
      }))
    }
  }
}
