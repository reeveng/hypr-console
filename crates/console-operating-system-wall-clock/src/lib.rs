//! The contract for observing time relative to the Unix epoch.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;
use console_core_time::{Duration, WithinLimitsDuration};

#[doc = "A timestamp relative to 1970-01-01 00:00:00 UTC, with subsecond precision and leap seconds excluded."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixTime {
  BeforeEpoch(Duration),
  SinceEpoch(Duration),
}

impl UnixTime {
  pub const fn since_epoch_or_zero(self) -> Result<Duration, Never> {
    Ok(match self {
      Self::BeforeEpoch(_) => Duration::ZERO,
      Self::SinceEpoch(duration) => duration,
    })
  }

  pub const fn elapsed_since(self, earlier: Self) -> Result<Option<Duration>, Never> {
    Ok(match (self, earlier) {
      (Self::SinceEpoch(now), Self::SinceEpoch(then)) => now.checked_sub(then),
      (Self::BeforeEpoch(now), Self::BeforeEpoch(then)) => then.checked_sub(now),
      (Self::SinceEpoch(after), Self::BeforeEpoch(before)) => {
        let Ok(total) = WithinLimitsDuration(after).add(before);
        Some(total)
      }
      (Self::BeforeEpoch(Duration::ZERO), Self::SinceEpoch(Duration::ZERO)) => {
        Some(Duration::ZERO)
      }
      (Self::BeforeEpoch(_), Self::SinceEpoch(_)) => None,
    })
  }
}

pub trait WallClock {
  #[doc = "Uses services `Clock`."]
  fn now(&self) -> Result<UnixTime, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn wall_time<'dependency, TimeSource: WallClock + ?Sized>()
-> impl Effect<UnixTime, Never, &'dependency TimeSource> {
  |clock: &mut &'dependency TimeSource| clock.now()
}
