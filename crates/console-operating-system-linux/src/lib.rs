//! Linux adapters for the console's operating-system contracts.

#![cfg(target_os = "linux")]

pub use console_core_effect::portable::{Effect, run_shared};
pub use console_operating_system_compute::{compute_kernel, compute_map};
pub use console_operating_system_linux_interprocess_communication::{
  latch, shared_memory, sockets, unix_datagram, unix_stream,
};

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

pub mod calendar {
  pub use console_operating_system_linux_calendar::*;
  pub use console_operating_system_wall_clock_local::from_system_time;
}

pub mod wall_clock {
  pub use console_operating_system_linux_wall_clock::{LinuxWallClock, measurements};
}

#[cfg(feature = "camera")]
pub mod camera {
  pub use console_operating_system_linux_camera::*;
}

pub mod configuration {
  pub use console_operating_system_configuration::*;
}

pub mod descriptor_wait {
  pub use console_operating_system_linux_descriptor_polling::{Conditions, WatchSource};
  pub use console_operating_system_linux_descriptor_polling::{
    LocalPolling, Polling, Readiness, Wake, wait,
  };
}

#[cfg(feature = "direct-display")]
pub use console_operating_system_linux_display::display;

pub mod events {
  pub use console_operating_system_linux_events::*;
}

pub mod file_changes {
  pub use console_operating_system_linux_file_watching::{
    Directories, LocalWatches, NoticeBuffer, TreeWatch, WatchControl, WatchRound, notifications,
  };
}

pub mod files {
  pub mod access;
  pub use console_core_atomic_writes::filesystem::open_nonblocking_lock_file;
  pub use console_operating_system_linux_files::{
    Privilege, RequiredAccess, available_bytes, effective_privilege, real_privilege,
    require_effective_executable, require_real_access,
  };
  pub use console_operating_system_unix::{LocalFileDescriptors, RegularFiles, file_paths};
}

pub mod gio {
  pub use console_operating_system_linux_gio::*;
}

pub mod hypertext_transfer {
  pub use console_operating_system_linux_hypertext_transfer::*;
}

#[cfg(feature = "kms")]
pub use console_operating_system_linux_display::kms;

#[cfg(feature = "vulkan-display")]
pub use console_operating_system_linux_display::vulkan;

pub mod mounts {
  pub use console_operating_system_linux_mounts::*;
}

pub mod notification {
  pub use console_operating_system_linux_notifications::*;
}

pub mod processes {
  pub use console_operating_system_linux_processes::*;
}

pub mod program_lifetime {
  pub use console_core_processes::pipe::{
    LocalPipes, PipeReady, PipeService, TimedPipe, TimedReadPipe, TimedReader,
  };
  pub use console_operating_system_process_supervision_local::{
    BoundToParent, Exit, Forked, LocalSignals, LocalStopControls, LocalSupervision,
    ProcessHandle, ProcessIdentity, ProcessSignals, Shutdown, StopControls, StopSocket,
    alongside, forked, read_line_until, signal, start_command_in_own_session, stop_and_wait,
    terminate_and_wait,
  };
  pub use console_program_lifetime::{Children, LocalChildren};
  pub use console_waiting::clock::{LiveClock, SystemMonotonicClock};
}

pub mod program_runtime {
  pub mod background_job {
    pub use console_operating_system_linux_background_job::*;
  }

  pub mod compute {
    pub use console_operating_system_linux_compute::*;
  }

  pub use console_operating_system_linux_program_runtime::*;
}

pub mod screen_capture {
  pub use console_operating_system_linux_screen_capture::*;
}

pub mod systemd {
  pub use console_operating_system_linux_systemd::*;
}

pub mod timer {
  pub use console_operating_system_linux_timers::*;
}

#[cfg(feature = "wayland")]
pub mod wayland {
  pub use console_wayland::*;
}

#[cfg(feature = "login")]
pub mod login {
  pub use console_operating_system_linux_login::*;
}

#[cfg(all(target_os = "linux", feature = "real-time-communication"))]
pub mod real_time_communication {
  pub use console_operating_system_linux_real_time_communication::*;
}
