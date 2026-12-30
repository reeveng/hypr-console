//! What time it is, for a program that is frozen and thawed.
//!
//! The daemon guards against acting on what piled up while no one was
//! listening: a turn that arrives far later than the one before it is a turn
//! the machine was not running for, and what queued in the gap is thrown away
//! rather than acted on. `turning::AWAY_SECONDS` is that guard and the comment
//! on it is the reason it exists.
//!
//! It was blind to the largest gap there is. `std::time::Instant` is
//! `CLOCK_MONOTONIC` on Linux, and `CLOCK_MONOTONIC` stops while the machine
//! is suspended. Measured on the device after a day and a half, it stood
//! eleven hours and forty-six minutes behind the time that had really passed.
//! So a handheld shut in a bag overnight woke, asked how long it had been, was
//! told twenty milliseconds, and acted on every button pressed the evening
//! before -- in order, in one instant, against a desktop that had moved on.
//! What that did on this machine is in the journal: a burst of panels opening
//! and closing, and then Legion left, which leaves the desktop for Game Mode
//! and takes the session down with it.
//!
//! `CLOCK_BOOTTIME` is the same clock with the sleeping counted. It is the
//! only difference between the two, and it is the whole of what was wrong.
//!
//! The guard used to read the gap between two turns, which held while a turn
//! came fifty times a second whatever happened. It no longer does: the loop
//! waits for a press when nothing it holds needs looking at, and a minute of
//! nobody touching the machine is a minute between two turns that the machine
//! was running for. So a [`Instant`] carries both clocks, and what the guard
//! reads is how far they drew apart, which is the sleeping and nothing else.

use console_core_never::Never;
use console_core_time::{Duration, MonotonicClock, monotonic_time};
use console_operating_system::timer::{LinuxBoottime, LinuxMonotonic};
use console_operating_system::{Effect, run_shared};

#[derive(Debug, Clone, Copy, Default, PartialEq, PartialOrd)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner value is fractional seconds at the precision supplied by the Linux clock"
  )
)]
pub struct Seconds(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instant {
  pub since_boot: Seconds,
  pub suspended: Seconds,
}

#[must_use = "this effect does nothing until it is run"]
pub fn now<'clock, Dependency: MonotonicClock<Instant = Instant>>()
-> impl Effect<Instant, Never, &'clock Dependency> {
  monotonic_time()
}

pub struct LocalTime;

impl MonotonicClock for LocalTime {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    let Ok(booted) = run_shared(monotonic_time(), &LinuxBoottime);
    let Ok(running) = run_shared(monotonic_time(), &LinuxMonotonic);

    sampled(booted, running)
  }
}

fn sampled(booted: Duration, running: Duration) -> Result<Instant, Never> {
  let since_boot = booted.as_secs_f64();
  let running_seconds = running.as_secs_f64();

  Ok(Instant {
    since_boot: Seconds(since_boot),
    suspended: Seconds((since_boot - running_seconds).max(0.0)),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::DurationArithmetic;
  use console_waiting::clock::{Clock, LiveClock};

  #[test]
  fn elapsed_suspend_is_the_difference_between_the_two_clocks() {
    let booted = Duration::from_secs(14);
    let running = Duration::from_secs(10);
    let Ok(paused) = sampled(booted, running);
    let Ok(later_running) = sampled(running, booted);

    assert_eq!(paused.since_boot, Seconds(14.0));
    assert_eq!(paused.suspended, Seconds(4.0));
    assert_eq!(later_running.suspended, Seconds(0.0));
  }

  #[test]
  fn it_answers_with_a_time_the_machine_has_been_up() {
    let Ok(up) = run_shared(monotonic_time(), &LinuxBoottime);

    assert!(
      up > Duration::ZERO,
      "a booted machine has been up for some seconds"
    );
  }

  #[test]
  fn it_goes_forwards() {
    let Ok(first) = run_shared(monotonic_time(), &LinuxBoottime);

    let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(20)));

    let Ok(later) = run_shared(monotonic_time(), &LinuxBoottime);

    assert!(later > first);
  }

  #[test]
  fn it_is_never_behind_the_clock_that_stops_for_a_suspend() {
    let Ok(booted) = run_shared(monotonic_time(), &LinuxBoottime);
    let Ok(monotonic) = run_shared(monotonic_time(), &LinuxMonotonic);

    assert!(booted >= monotonic.within_limits_subtract(Duration::from_millis(50)));
  }

  #[test]
  fn a_machine_that_has_not_slept_since_the_last_look_has_not_drawn_apart() {
    let Ok(first) = run_shared(now(), &LocalTime);

    let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(20)));

    let Ok(later) = run_shared(now(), &LocalTime);

    assert!(later.since_boot > first.since_boot);
    assert!(
      (later.suspended.0 - first.suspended.0).abs() < 0.01,
      "{first:?} then {later:?}"
    );
  }

  #[test]
  fn it_agrees_with_what_the_kernel_calls_uptime() -> Result<(), Box<dyn std::error::Error>> {
    let said = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text("/proc/uptime"),
    ) {
      Ok(said) => said,
      Err(_no_proc_uptime_here) => return Ok(()),
    };
    let first = said
      .split_whitespace()
      .next()
      .ok_or("a first word in /proc/uptime")?;
    let (seconds, hundredths) = first
      .split_once('.')
      .ok_or("uptime in hundredths of a second")?;
    let fraction = match hundredths.as_bytes() {
      [b'0'..=b'9', b'0'..=b'9'] => hundredths.parse::<u32>()?,
      _ => return Err(Box::from("invalid hundredths in /proc/uptime")),
    };
    let whole = seconds.parse::<u64>()?;
    let uptime = Duration::from_secs(whole)
      .within_limits_add(Duration::from_millis(10).within_limits_multiply(fraction));
    let Ok(booted) = run_shared(monotonic_time(), &LinuxBoottime);

    assert!(
      booted.abs_diff(uptime) < Duration::from_secs(2),
      "the kernel says the machine has been up {uptime:?} and this says {booted:?}"
    );

    Ok(())
  }
}
