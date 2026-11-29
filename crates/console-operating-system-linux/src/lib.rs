//! Linux adapters for the console's operating-system contracts.

#![cfg(target_os = "linux")]
#![feature(process_setsid)]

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

pub mod configuration;
pub mod cpu;
pub mod events;
pub mod file_changes;
pub mod latch;
pub mod notification;
pub mod program_lifetime;
pub mod program_runtime;
pub mod systemd;
pub mod unix_stream;
