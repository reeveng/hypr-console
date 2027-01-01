//! Only forward optional capabilities requested through the public facade.

pub use console_operating_system_linux::{
  battery, compute_kernel, compute_map, descriptor_wait, events, file_changes, gio,
  hypertext_transfer, latch, mounts, notification, processor_boost, processes, program_lifetime, program_runtime,
  recovery, resource_usage, screen_capture, shared_memory, sockets, systemd, timer,
  unix_datagram, unix_stream,
};

pub mod configuration {
  use crate::Effect;
  pub use console_operating_system_linux::configuration::*;
  use console_program_contract::configuration::Error;

  pub fn user_record(location: RecordLocation<'_>) -> Result<Option<ConfigurationFile>, Error> {
    for_user(location).run(&mut UserStore).map(Some)
  }
}

#[cfg(feature = "camera")]
pub use console_operating_system_linux::camera;
#[cfg(feature = "direct-display")]
pub use console_operating_system_linux::display;
#[cfg(feature = "raw-input")]
pub use console_operating_system_linux::input;
#[cfg(feature = "keyboard")]
pub use console_operating_system_linux::keyboard;
#[cfg(feature = "kms")]
pub use console_operating_system_linux::kms;
#[cfg(feature = "login")]
pub use console_operating_system_linux::login;
#[cfg(feature = "real-time-communication")]
pub use console_operating_system_linux::real_time_communication;
#[cfg(feature = "vulkan-display")]
pub use console_operating_system_linux::vulkan;
#[cfg(feature = "wayland")]
pub use console_operating_system_linux::wayland;
