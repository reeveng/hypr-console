//! Wall-clock observations from the Linux realtime clock.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system_wall_clock::{UnixTime, WallClock};
use rustix::time::{ClockId, Timespec, clock_gettime};

#[derive(Clone, Copy)]
pub struct LinuxWallClock;

impl WallClock for LinuxWallClock {
  fn now(&self) -> Result<UnixTime, Never> {
    unix_time(clock_gettime(ClockId::Realtime))
  }
}

fn unix_time(timestamp: Timespec) -> Result<UnixTime, Never> {
  let fraction = match u64::try_from(timestamp.tv_nsec) {
    Ok(nanoseconds) => Duration::from_nanos(nanoseconds),
    Err(_negative_nanoseconds) => Duration::ZERO,
  };

  Ok(match u64::try_from(timestamp.tv_sec) {
    Ok(seconds) => UnixTime::SinceEpoch(Duration::from_secs(seconds).within_limits_add(fraction)),
    Err(_before_epoch) => {
      let seconds = Duration::from_secs(timestamp.tv_sec.unsigned_abs());

      UnixTime::BeforeEpoch(seconds.within_limits_subtract(fraction))
    }
  })
}

pub mod measurements;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn unix_timestamps_keep_the_fraction_on_either_side_of_the_epoch() {
    let before = Timespec {
      tv_sec: -1,
      tv_nsec: 750_000_000,
    };
    let after = Timespec {
      tv_sec: 1,
      tv_nsec: 250_000_000,
    };

    assert_eq!(
      unix_time(before),
      Ok(UnixTime::BeforeEpoch(Duration::from_millis(250)))
    );
    assert_eq!(
      unix_time(after),
      Ok(UnixTime::SinceEpoch(Duration::from_millis(1250)))
    );
  }
}
