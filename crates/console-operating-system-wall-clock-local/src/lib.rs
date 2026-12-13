//! Select a host clock for the target operating system.

#![cfg(any(unix, windows))]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_operating_system_wall_clock::{UnixTime, WallClock};
pub use console_operating_system_wall_clock_standard_library::from_system_time;

#[derive(Clone, Copy)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
  #[cfg(target_os = "linux")]
  fn now(&self) -> Result<UnixTime, Never> {
    console_operating_system_wall_clock_linux::LinuxWallClock.now()
  }

  #[cfg(not(target_os = "linux"))]
  fn now(&self) -> Result<UnixTime, Never> {
    console_operating_system_wall_clock_standard_library::StandardLibraryWallClock.now()
  }
}
