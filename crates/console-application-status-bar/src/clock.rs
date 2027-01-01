//! What the clock says, and the three things that change what it says.
//!
//! waybar has a clock of its own and it drew this one until the hour became a
//! thing someone chooses. Its format is a line in a file the manifest owns and
//! rewrites on every apply, so a panel that wrote a person's choice into it
//! would be writing into something that puts it back. That is the same argument
//! the readings along the right are ours for, and the same answer.
//!
//! What it waits for is the minute changing, which can be asked without asking
//! anyone: the wall clock is a number the program already has. `date` is run
//! only when the answer is going to be different, which is once a minute rather
//! than once a second, because a handheld that spends a process a second on a
//! clock is a handheld with a shorter afternoon.
//!
//! Two other things change the words without changing the minute:
//! `/etc/localtime`, which is where the zone is, and the file the chosen shape
//! is kept in. Both are a stat, and both mean someone has just pressed a row
//! and is looking at the bar to see whether it worked. So what is watched is
//! all three together, and [`Standing`] is the three of them as one answer.

use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_time::Duration;
use console_device_preferences::LocalDefaults;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use console_core_never::Never;
use console_device_default_applications::clock::{self, Clock};
use console_operating_system::Effect;
use console_operating_system::calendar;
use console_operating_system::wall_clock::{SystemWallClock, from_system_time};
use console_operating_system_wall_clock::wall_time;

const ZONE: &str = "/etc/localtime";

const MINUTE: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
  minute: u64,
  zone: Duration,
  told: Duration,
}

pub trait ClockServices {
  fn elapsed(&mut self) -> Result<Duration, Never>;

  fn changed(&mut self, at: &Path) -> Result<Duration, Never>;

  fn settings_path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn clock_format(&mut self) -> Result<Clock, Never>;

  fn formatted(&mut self, shape: &str) -> io::Result<String>;
}

pub struct LocalClock;

impl LocalClock {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
  }
}

impl ClockServices for LocalClock {
  fn elapsed(&mut self) -> Result<Duration, Never> {
    let Ok(sample) = wall_time().run(&mut &SystemWallClock);
    sample.since_epoch_or_zero()
  }

  fn changed(&mut self, at: &Path) -> Result<Duration, Never> {
    changed(at)
  }

  fn settings_path(&mut self) -> Result<Option<PathBuf>, Never> {
    LocalDefaults::run(console_device_preferences::where_())
  }

  fn clock_format(&mut self) -> Result<Clock, Never> {
    clock::LocalDefaults::run(clock::clock())
  }

  fn formatted(&mut self, shape: &str) -> io::Result<String> {
    calendar::formatted(shape).run(&mut calendar::Local)
  }
}

fn since(when: SystemTime) -> Result<Duration, Never> {
  let Ok(sample) = from_system_time(when);
  sample.since_epoch_or_zero()
}

fn changed(at: &Path) -> Result<Duration, Never> {
  let held = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(at),
  ) {
    Ok(held) => held,
    Err(_nothing_there_yet_to_have_changed) => return Ok(Duration::ZERO),
  };

  let when = match held.modified() {
    Ok(when) => when,
    Err(_this_filesystem_keeps_no_stamp) => return Ok(Duration::ZERO),
  };

  since(when)
}

#[must_use = "this effect does nothing until it is run"]
pub fn current<Dependency: ClockServices>() -> impl Effect<Standing, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(since) = services.elapsed();
    let minute = since.as_secs().within_limits_divide(MINUTE);
    let Ok(zone) = services.changed(Path::new(ZONE));
    let Ok(at) = services.settings_path();
    let Ok(told) = match at {
      Some(at_2) => services.changed(&at_2),
      None => Ok(Duration::ZERO),
    };

    Ok(Standing { minute, zone, told })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn until_the_minute_turns<Dependency: ClockServices>()
-> impl Effect<Duration, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(since) = services.elapsed();
    let seconds = since.as_secs();
    let into = seconds.within_limits_subtract(
      seconds
        .within_limits_divide(MINUTE)
        .within_limits_multiply(MINUTE),
    );

    Ok(Duration::from_secs(MINUTE.within_limits_subtract(into)))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn format_time<Dependency: ClockServices>(
  clock: Clock,
) -> impl Effect<String, Never, Dependency> {
  move |services: &mut Dependency| formatted(clock, services)
}

fn formatted(clock: Clock, services: &mut impl ClockServices) -> Result<String, Never> {
  let Ok(shape) = clock.shape();

  Ok(match services.formatted(shape) {
    Ok(reading) => reading.trim().to_owned(),
    Err(fault) => {
      console_core_logging::warn!("could not read the current time: {fault}");
      String::new()
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn now<Dependency: ClockServices>() -> impl Effect<String, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(clock) = services.clock_format();

    format_time(clock).run(services)
  }
}

pub fn time_only(reading: &str) -> Result<&str, Never> {
  Ok(reading.rsplit_once("  ").map_or(reading, |(_, time)| time))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_wait_for_the_minute_is_never_nothing_and_never_more_than_a_minute() {
    let Ok(until) = LocalClock::run(until_the_minute_turns());

    assert!(
      until > Duration::ZERO,
      "the bar would spin on a minute that has already turned"
    );
    assert!(until <= Duration::from_secs(MINUTE));
  }

  #[test]
  fn the_clock_is_the_minute_the_zone_and_the_shape_someone_chose() {
    let Ok(one) = LocalClock::run(current());
    let Ok(again) = LocalClock::run(current());

    assert_eq!(one, again, "two readings a moment apart disagreed");
  }
}
