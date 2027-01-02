//! Native providers for ConsoleOS. Firmware and device access stay in the boot adapter.

#![no_std]
#![forbid(unsafe_code)]

pub mod background_job {
  pub use console_operating_system_consoleos_background_job::*;
}

pub mod battery {
  pub use console_operating_system_consoleos_battery::*;
}

pub mod block_channel;

pub mod calendar {
  pub use console_operating_system_consoleos_calendar::*;
}

pub mod camera {
  pub use console_operating_system_consoleos_camera::*;
}

pub mod compute {
  pub use console_operating_system_consoleos_compute::*;
}

pub mod descriptor_polling {
  pub use console_operating_system_consoleos_descriptor_polling::*;
}

pub mod display {
  pub use console_operating_system_consoleos_display::*;
}

pub mod document_handlers {
  pub use console_operating_system_consoleos_document_handlers::*;
}

pub mod document_transfer;

pub mod events {
  pub use console_operating_system_consoleos_events::*;
}

pub mod file_versions {
  pub use console_operating_system_consoleos_file_versions::*;
}

pub mod file_watching {
  pub use console_operating_system_consoleos_file_watching::*;
}

pub mod files {
  pub use console_operating_system_consoleos_files::*;
}

pub mod filesystem;

#[cfg(feature = "hypertext-transfer")]
pub mod hypertext_transfer {
  pub use console_operating_system_consoleos_hypertext_transfer::*;
}

pub mod input {
  pub use crate::keyboard::{Keyboard, Mapping, character, layout, lookup};
  pub use console_operating_system_consoleos_input::*;
}

pub mod keyboard {
  pub use console_operating_system_consoleos_keyboard::*;
}

pub mod interprocess_communication {
  pub use console_operating_system_consoleos_interprocess_communication::*;
}

pub mod login {
  pub use console_operating_system_consoleos_login::*;
}

pub mod mounts {
  pub use console_operating_system_consoleos_mounts::*;
}

pub mod notifications {
  pub use console_operating_system_consoleos_notifications::*;
  pub use console_operating_system_consoleos_programs::notifications::*;
}

pub mod pixel_buffers {
  pub use console_operating_system_consoleos_pixel_buffers::*;
}

pub mod process_groups {
  pub use console_operating_system_consoleos_process_groups::*;
}

pub mod process_supervision {
  pub use console_operating_system_consoleos_process_supervision::*;
}

pub mod processes {
  pub use console_operating_system_consoleos_processes::*;
}

pub mod processor_budget {
  pub use console_operating_system_consoleos_processor_budget::*;
}

pub mod publication;

pub mod program_runtime {
  pub use console_operating_system_consoleos_program_runtime::*;
}

pub mod programs {
  pub use console_operating_system_consoleos_programs::*;
}

pub mod real_time_communication {
  pub use console_operating_system_consoleos_real_time_communication::*;
}

pub mod resource_usage {
  pub use console_operating_system_consoleos_resource_usage::*;
}

pub mod screen_capture {
  pub use console_operating_system_consoleos_screen_capture::*;
}

pub mod software {
  pub use console_operating_system_consoleos_software::*;
}

pub mod timers {
  pub use console_operating_system_consoleos_timers::*;
}

pub mod wall_clock {
  pub use console_operating_system_consoleos_wall_clock::*;
}
