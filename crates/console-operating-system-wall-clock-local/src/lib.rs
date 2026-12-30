//! Select a host clock for the target operating system.

#![cfg(any(unix, windows))]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_operating_system_standard_library_wall_clock::from_system_time;
use console_operating_system_wall_clock::UnixTime;
pub use console_operating_system_wall_clock::{WallClock, wall_time};

#[derive(Clone, Copy)]
pub struct SystemWallClock;

cfg_select! {
  target_os = "linux" => {
    use console_operating_system_linux_wall_clock::LinuxWallClock;
    pub use console_operating_system_linux_wall_clock::measurements;
    const CLOCK: LinuxWallClock = LinuxWallClock;
  }
  _ => {
    use console_operating_system_standard_library_wall_clock::StandardLibraryWallClock;
    const CLOCK: StandardLibraryWallClock = StandardLibraryWallClock;
  }
}

impl WallClock for SystemWallClock {
  fn now(&self) -> Result<UnixTime, Never> {
    CLOCK.now()
  }
}
