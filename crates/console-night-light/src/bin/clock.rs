//! A realtime wakeup follows wall-clock jumps and catches up after suspend.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use console_core_never::Never;
use console_core_time::Effect;
use console_operating_system_linux::run_shared;
use console_operating_system_linux::timer::{self, Clock, Deadline, Readiness, Timers};
use console_operating_system_wall_clock::{UnixTime, WallClock, wall_time};

const SECONDS_PER_MINUTE: i64 = 60;

pub struct MinuteTimer(OwnedFd);

impl MinuteTimer {
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<Dependency: Timers>() -> impl Effect<Self, io::Error, Dependency> {
    |timers: &mut Dependency| timer::open(Clock::Realtime).run(timers).map(Self)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn arm<Dependency: Timers + WallClock>(&self) -> impl Effect<i64, io::Error, Dependency> {
    move |timers: &mut Dependency| {
      let Ok(reading) = run_shared(wall_time(), timers);
      let Ok(now) = seconds(reading);
      let next = now
        .saturating_sub(now.rem_euclid(SECONDS_PER_MINUTE))
        .saturating_add(SECONDS_PER_MINUTE);
      timer::arm(self.as_fd(), Deadline::AtUnixSecond(next)).run(timers)?;

      Ok(now)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn tick<Dependency: Timers + WallClock>(
    &self,
  ) -> impl Effect<Option<i64>, io::Error, Dependency> {
    move |timers: &mut Dependency| {
      let ready = timer::read(self.as_fd()).run(timers)?;

      match ready {
        Readiness::Expired | Readiness::ClockChanged => self.arm().run(timers).map(Some),
        Readiness::Pending => Ok(None),
      }
    }
  }
}

fn seconds(reading: UnixTime) -> Result<i64, Never> {
  let (whole, negative) = match reading {
    UnixTime::SinceEpoch(duration) => (duration.as_secs(), false),
    UnixTime::BeforeEpoch(duration) => {
      let remainder = u64::from(duration.subsec_nanos() > 0);
      (duration.as_secs().saturating_add(remainder), true)
    }
  };

  Ok(match (i64::try_from(whole), negative) {
    (Ok(whole_2), false) => whole_2,
    (Ok(whole_3), true) => whole_3.saturating_neg(),
    (Err(_past_range), false) => i64::MAX,
    (Err(_past_range), true) => i64::MIN,
  })
}

impl AsFd for MinuteTimer {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;
  use console_operating_system_linux::timer::LocalTimers;

  #[test]
  fn a_realtime_second_rounds_down_on_both_sides_of_the_epoch() {
    let fraction = Duration::from_millis(1500);

    assert_eq!(seconds(UnixTime::SinceEpoch(fraction)), Ok(1));
    assert_eq!(seconds(UnixTime::BeforeEpoch(fraction)), Ok(-2));
  }

  #[test]
  fn a_clock_change_rearms_for_the_next_minute_of_the_new_time() -> io::Result<()> {
    let mut timers = ChangedClock { armed: None };
    let timer = MinuteTimer::new().run(&mut timers)?;
    let tick = timer.tick().run(&mut timers)?;

    assert_eq!(tick, Some(127));
    assert_eq!(timers.armed, Some(180));

    Ok(())
  }

  struct ChangedClock {
    armed: Option<i64>,
  }

  impl WallClock for ChangedClock {
    fn now(&self) -> Result<UnixTime, Never> {
      Ok(UnixTime::SinceEpoch(Duration::from_secs(127)))
    }
  }

  impl Timers for ChangedClock {
    fn open(&mut self, clock: Clock) -> io::Result<OwnedFd> {
      LocalTimers::run(timer::open(clock))
    }

    fn arm(&mut self, _descriptor: BorrowedFd<'_>, deadline: Deadline) -> io::Result<()> {
      match deadline {
        Deadline::AtUnixSecond(seconds) => {
          self.armed = Some(seconds);

          Ok(())
        }
        Deadline::After(_) | Deadline::Disarmed => {
          Err(io::Error::from(io::ErrorKind::InvalidInput))
        }
      }
    }

    fn read(&mut self, _descriptor: BorrowedFd<'_>) -> io::Result<Readiness> {
      Ok(Readiness::ClockChanged)
    }
  }
}
