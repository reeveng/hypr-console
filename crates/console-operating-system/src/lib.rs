//! Target selection for hosted applications and services.
//! Portable machines depend on their capability contracts directly.

#![forbid(unsafe_code)]

pub mod identifiers {
  pub use console_core_randomness::{
    Identifiers, SharedRegistry, SystemRandomness, reserve_identifier,
  };
  pub use console_core_universally_unique_identifiers::*;
}

pub use console_core_state_machine::portable::{Effect, run_shared};

#[cfg(target_os = "linux")]
pub use console_operating_system_linux::{
  battery, compute_kernel, compute_map, configuration, descriptor_wait, events, file_changes,
  gio, hypertext_transfer, latch, mounts, notification, processes, program_lifetime,
  program_runtime, resource_usage, screen_capture, shared_memory, sockets, systemd, timer,
  unix_datagram, unix_stream,
};

#[cfg(any(unix, windows))]
pub mod files {
  pub use console_operating_system_files_local::*;
  #[cfg(target_os = "linux")]
  pub use console_operating_system_linux::files::*;
}

#[cfg(target_os = "macos")]
pub use console_operating_system_macos::desktop_appearance;
#[cfg(windows)]
pub use console_operating_system_windows::desktop_appearance;

#[cfg(all(target_os = "linux", feature = "camera"))]
pub use console_operating_system_linux::camera;

#[cfg(all(target_os = "linux", feature = "raw-input"))]
pub use console_operating_system_linux::input;

#[cfg(all(target_os = "linux", feature = "direct-display"))]
pub use console_operating_system_linux::display;

#[cfg(all(target_os = "linux", feature = "kms"))]
pub use console_operating_system_linux::kms;

#[cfg(all(target_os = "linux", feature = "vulkan-display"))]
pub use console_operating_system_linux::vulkan;

#[cfg(all(target_os = "linux", feature = "wayland"))]
pub use console_operating_system_linux::wayland;

#[cfg(all(target_os = "linux", feature = "login"))]
pub use console_operating_system_linux::login;

#[cfg(all(target_os = "linux", feature = "real-time-communication"))]
pub use console_operating_system_linux::real_time_communication;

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
