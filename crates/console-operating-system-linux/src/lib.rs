//! Linux adapters for the console's operating-system contracts.

#![cfg(target_os = "linux")]
#![feature(process_setsid)]

pub use console_core_effect::portable::{Effect, run_shared};

pub mod battery {
  pub use console_operating_system_linux_battery::*;
}

#[cfg(feature = "raw-input")]
pub mod input {
  pub use console_operating_system_linux_input::*;
}

pub mod resource_usage {
  pub use console_operating_system_linux_resource_usage::*;
}

pub mod calendar;
#[cfg(feature = "camera")]
pub mod camera;
pub mod configuration;
pub mod cpu;
pub mod events;
pub mod file_changes;
pub mod files;
pub mod gio;
pub mod latch;
pub mod notification;
pub mod program_lifetime;
pub mod program_runtime;
pub mod screen_capture;
pub mod systemd;
pub mod unix_datagram;
pub mod unix_stream;
