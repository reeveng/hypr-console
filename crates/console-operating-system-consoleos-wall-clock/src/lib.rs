//! Project a trusted wall-clock sample using monotonic elapsed time.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_time::{Duration, DurationArithmetic, ElapsedTime, MonotonicClock};
pub use console_operating_system_wall_clock::{UnixTime, WallClock};

pub struct Clock<M> {
  source: M,
  sampled: Duration,
  epoch: Duration,
}

impl<M: MonotonicClock<Instant = Duration>> Clock<M> {
  #[doc = "Only construct after the platform has supplied a valid post-1970 observation."]
  pub fn synchronize(source: M, epoch: Duration) -> Result<Self, Never> {
    let Ok(sampled) = source.now();
    Ok(Self {
      source,
      sampled,
      epoch,
    })
  }
}

impl<M: MonotonicClock<Instant = Duration>> WallClock for Clock<M> {
  fn now(&self) -> Result<UnixTime, Never> {
    let Ok(current) = self.source.now();
    let elapsed = current.time_since_or_zero(self.sampled);
    Ok(UnixTime::SinceEpoch(self.epoch.within_limits_add(elapsed)))
  }
}
