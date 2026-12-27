//! Observe and convert timestamps supplied by the Rust standard library.

#![cfg(any(unix, windows))]
#![forbid(unsafe_code)]

use std::time::{SystemTime, UNIX_EPOCH};

use console_core_never::Never;
use console_operating_system_wall_clock::{UnixTime, WallClock};

#[derive(Clone, Copy)]
pub struct StandardLibraryWallClock;

impl WallClock for StandardLibraryWallClock {
  #[cfg_attr(
    all(dylint_lib = "explicit039_no_reading_the_clock", not(test)),
    expect(
      explicit039_no_reading_the_clock,
      reason = "this provider reads the platform wall clock for hosted drivers"
    )
  )]
  fn now(&self) -> Result<UnixTime, Never> {
    from_system_time(SystemTime::now())
  }
}

pub fn from_system_time(when: SystemTime) -> Result<UnixTime, Never> {
  Ok(match when.duration_since(UNIX_EPOCH) {
    Ok(duration) => UnixTime::SinceEpoch(duration),
    Err(before) => UnixTime::BeforeEpoch(before.duration()),
  })
}
