//! Clock readings for process and presentation timing.

use console_core_never::Never;
use console_core_time::Duration;
use rustix::time::{ClockId, DynamicClockId, Timespec, clock_gettime, clock_gettime_dynamic};
use std::io;

#[cfg_attr(
  dylint_lib = "explicit011_no_as_cast",
  allow(
    explicit011_no_as_cast,
    reason = "the kernel's number for the clock is the enum's discriminant, and `as` is the only way rustix lets it be read"
  )
)]
pub const MONOTONIC_ID: i64 = ClockId::Monotonic as i64;

pub fn ticks_per_second() -> Result<u64, Never> {
  Ok(rustix::param::clock_ticks_per_second())
}

fn elapsed(when: Timespec) -> io::Result<Duration> {
  Duration::try_from(when).map_err(|_| {
    io::Error::new(
      io::ErrorKind::InvalidData,
      format!("invalid time {}s {}ns", when.tv_sec, when.tv_nsec),
    )
  })
}

pub fn monotonic() -> io::Result<Duration> {
  elapsed(clock_gettime(ClockId::Monotonic))
}

pub fn process_time() -> io::Result<Duration> {
  elapsed(clock_gettime(ClockId::ProcessCPUTime))
}

pub fn since_boot() -> io::Result<Option<Duration>> {
  match clock_gettime_dynamic(DynamicClockId::Boottime) {
    Ok(when) => elapsed(when).map(Some),
    Err(_unavailable) => Ok(None),
  }
}
