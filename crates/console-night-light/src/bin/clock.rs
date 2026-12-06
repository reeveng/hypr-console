//! A realtime wakeup follows wall-clock jumps and catches up after suspend.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use console_core_never::Never;
use console_core_time::{Effect, UnixTime, WallClock};
use console_operating_system_linux::calendar::LinuxClock;
use rustix::io::Errno;
use rustix::time::{
  Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
  timerfd_settime,
};

const SECONDS_PER_MINUTE: i64 = 60;

pub trait Timers: WallClock {
  fn create(&mut self) -> io::Result<OwnedFd>;

  fn arm(&mut self, descriptor: BorrowedFd<'_>, unix_seconds: i64) -> io::Result<()>;

  fn read(&mut self, descriptor: BorrowedFd<'_>) -> Result<(), Errno>;
}

pub struct LocalTimers;

impl LocalTimers {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self)
  }
}

impl WallClock for LocalTimers {
  fn now(&self) -> Result<UnixTime, Never> {
    LinuxClock.now()
  }
}

impl Timers for LocalTimers {
  fn create(&mut self) -> io::Result<OwnedFd> {
    let descriptor = timerfd_create(
      TimerfdClockId::Realtime,
      TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;

    Ok(descriptor)
  }

  fn arm(&mut self, descriptor: BorrowedFd<'_>, unix_seconds: i64) -> io::Result<()> {
    let _previous = timerfd_settime(
      descriptor,
      TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
      &Itimerspec {
        it_interval: Timespec::default(),
        it_value: Timespec {
          tv_sec: unix_seconds,
          tv_nsec: 0,
        },
      },
    )?;

    Ok(())
  }

  fn read(&mut self, descriptor: BorrowedFd<'_>) -> Result<(), Errno> {
    let mut count = [0; 8];
    let _bytes = rustix::io::read(descriptor, &mut count)?;

    Ok(())
  }
}

pub struct MinuteTimer(OwnedFd);

impl MinuteTimer {
  #[must_use]
  pub fn new<Dependency: Timers>() -> impl Effect<Self, io::Error, Dependency> {
    |timers: &mut Dependency| timers.create().map(Self)
  }

  #[must_use]
  pub fn arm<Dependency: Timers>(&self) -> impl Effect<i64, io::Error, Dependency> {
    move |timers: &mut Dependency| {
      let Ok(reading) = timers.now();
      let Ok(now) = seconds(reading);
      let next = now
        .saturating_sub(now.rem_euclid(SECONDS_PER_MINUTE))
        .saturating_add(SECONDS_PER_MINUTE);
      timers.arm(self.as_fd(), next)?;

      Ok(now)
    }
  }

  #[must_use]
  pub fn tick<Dependency: Timers>(&self) -> impl Effect<Option<i64>, io::Error, Dependency> {
    move |timers: &mut Dependency| match timers.read(self.as_fd()) {
      Ok(()) | Err(Errno::CANCELED) => self.arm().run(timers).map(Some),
      Err(Errno::AGAIN | Errno::INTR) => Ok(None),
      Err(fault) => Err(io::Error::from(fault)),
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
  use std::time::Duration;

  #[test]
  fn a_realtime_second_rounds_down_on_both_sides_of_the_epoch() {
    let fraction = Duration::from_millis(1500);

    assert_eq!(seconds(UnixTime::SinceEpoch(fraction)), Ok(1));
    assert_eq!(seconds(UnixTime::BeforeEpoch(fraction)), Ok(-2));
  }
}
