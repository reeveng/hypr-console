//! Select a host clock for the target operating system.

#![cfg(any(unix, windows))]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_operating_system_standard_library_wall_clock::from_system_time;
use console_operating_system_wall_clock::{UnixTime, WallClock};

#[derive(Clone, Copy)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
  #[cfg(target_os = "linux")]
  fn now(&self) -> Result<UnixTime, Never> {
    console_operating_system_linux_wall_clock::LinuxWallClock.now()
  }

  #[cfg(not(target_os = "linux"))]
  fn now(&self) -> Result<UnixTime, Never> {
    console_operating_system_standard_library_wall_clock::StandardLibraryWallClock.now()
  }
}

#[cfg(target_os = "linux")]
pub use console_operating_system_linux_wall_clock::measurements;
