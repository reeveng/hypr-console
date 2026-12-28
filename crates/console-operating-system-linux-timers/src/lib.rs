//! Pollable Linux timers for monotonic delays and realtime deadlines.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};

use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::{Duration, MonotonicClock};
use console_operating_system_linux_wall_clock::LinuxWallClock;
use console_operating_system_wall_clock::{UnixTime, WallClock};
use rustix::io::Errno;
use rustix::time::{
  ClockId, DynamicClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec,
  clock_gettime, clock_gettime_dynamic, timerfd_create, timerfd_settime,
};

use console_core_effect::portable::Effect;

pub struct LinuxMonotonic;

impl MonotonicClock for LinuxMonotonic {
  type Instant = Duration;

  fn now(&self) -> Result<Self::Instant, Never> {
    duration(clock_gettime(ClockId::Monotonic))
  }
}

#[doc = "Time since boot including suspend, with a monotonic fallback on older kernels."]
pub struct LinuxBoottime;

impl MonotonicClock for LinuxBoottime {
  type Instant = Duration;

  fn now(&self) -> Result<Self::Instant, Never> {
    match clock_gettime_dynamic(DynamicClockId::Boottime) {
      Ok(when) => duration(when),
      Err(_boottime_unavailable) => LinuxMonotonic.now(),
    }
  }
}

fn duration(when: Timespec) -> Result<Duration, Never> {
  let Ok(seconds) = fitted(when.tv_sec);
  let Ok(nanoseconds) = fitted(when.tv_nsec);

  Ok(Duration::new(seconds, nanoseconds))
}

pub enum Clock {
  Monotonic,
  Realtime,
}

pub enum Deadline {
  After(Duration),
  AtUnixSecond(i64),
  Disarmed,
}

pub enum Readiness {
  Expired,
  ClockChanged,
  Pending,
}

pub trait Timers {
  fn open(&mut self, clock: Clock) -> io::Result<OwnedFd>;

  fn arm(&mut self, descriptor: BorrowedFd<'_>, deadline: Deadline) -> io::Result<()>;

  fn read(&mut self, descriptor: BorrowedFd<'_>) -> io::Result<Readiness>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn open<Dependency: Timers>(clock: Clock) -> impl Effect<OwnedFd, io::Error, Dependency> {
  move |timers: &mut Dependency| timers.open(clock)
}

#[must_use = "this effect does nothing until it is run"]
pub fn arm<Dependency: Timers>(
  descriptor: BorrowedFd<'_>,
  deadline: Deadline,
) -> impl Effect<(), io::Error, Dependency> {
  move |timers: &mut Dependency| timers.arm(descriptor, deadline)
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Dependency: Timers>(
  descriptor: BorrowedFd<'_>,
) -> impl Effect<Readiness, io::Error, Dependency> {
  move |timers: &mut Dependency| timers.read(descriptor)
}

pub struct LocalTimers;

impl LocalTimers {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl WallClock for LocalTimers {
  fn now(&self) -> Result<UnixTime, Never> {
    LinuxWallClock.now()
  }
}

impl Timers for LocalTimers {
  fn open(&mut self, clock: Clock) -> io::Result<OwnedFd> {
    let clock_id = match clock {
      Clock::Monotonic => TimerfdClockId::Monotonic,
      Clock::Realtime => TimerfdClockId::Realtime,
    };
    let descriptor = timerfd_create(clock_id, TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK)?;

    Ok(descriptor)
  }

  fn arm(&mut self, descriptor: BorrowedFd<'_>, deadline: Deadline) -> io::Result<()> {
    let (flags, value) = match deadline {
      Deadline::After(delay) => {
        let value =
          Timespec::try_from(delay.max(Duration::from_nanos(1))).map_err(io::Error::other)?;

        (TimerfdTimerFlags::empty(), value)
      }
      Deadline::AtUnixSecond(seconds) => (
        TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
        Timespec {
          tv_sec: seconds,
          tv_nsec: 0,
        },
      ),
      Deadline::Disarmed => (TimerfdTimerFlags::empty(), Timespec::default()),
    };
    let _previous = timerfd_settime(
      descriptor,
      flags,
      &Itimerspec {
        it_interval: Timespec::default(),
        it_value: value,
      },
    )?;

    Ok(())
  }

  fn read(&mut self, descriptor: BorrowedFd<'_>) -> io::Result<Readiness> {
    let mut count = [0; size_of::<u64>()];

    match rustix::io::read(descriptor, &mut count) {
      Ok(_bytes) => Ok(Readiness::Expired),
      Err(Errno::CANCELED) => Ok(Readiness::ClockChanged),
      Err(Errno::AGAIN | Errno::INTR) => Ok(Readiness::Pending),
      Err(fault) => Err(io::Error::from(fault)),
    }
  }
}
