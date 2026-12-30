//! Compose local providers for the Cargo target. A missing capability keeps
//! its contract's absence or failure outcome on hosts without a provider.

#![forbid(unsafe_code)]

pub use console_core_state_machine::portable::{Effect, run_shared};

cfg_select! {
  target_os = "linux" => {
    mod linux;
    pub use linux::*;
    #[cfg(test)]
    #[path = "battery.rs"]
    mod unmonitored;
    #[cfg(test)]
    #[path = "configuration.rs"]
    mod unconfigured;
  }
  _ => {
    pub mod battery;
    pub mod configuration;
  }
}

#[cfg(target_os = "macos")]
pub use console_operating_system_macos::desktop_appearance;
#[cfg(windows)]
pub use console_operating_system_windows::desktop_appearance;

#[cfg(any(unix, windows))]
pub mod files {
  pub use console_operating_system_files_local::*;
  #[cfg(target_os = "linux")]
  pub use console_operating_system_linux::files::*;
}

#[cfg(any(unix, windows))]
pub mod processor_budget {
  pub use console_operating_system_processor_budget_local::*;
}

#[cfg(any(unix, windows))]
pub mod wall_clock {
  #[cfg(target_os = "linux")]
  pub use console_operating_system_linux::wall_clock::LinuxWallClock;
  pub use console_operating_system_wall_clock_local::*;
}

pub mod calendar {
  pub use console_operating_system_calendar_local::{LocalCalendar, local};
  #[cfg(target_os = "linux")]
  pub use console_operating_system_linux::calendar::*;
}
