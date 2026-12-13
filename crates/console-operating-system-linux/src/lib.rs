//! Linux adapters for the console's operating-system contracts.

#![cfg(target_os = "linux")]

pub use console_core_effect::portable::{Effect, run_shared};
pub use console_operating_system_compute::{compute_kernel, compute_map};
pub use console_operating_system_linux_interprocess_communication::{
  latch, shared_memory, unix_datagram, unix_stream,
};

pub mod battery {
  pub use console_operating_system_battery_linux::*;
}

#[cfg(feature = "raw-input")]
pub mod input {
  pub use console_operating_system_linux_input::*;
}

pub mod resource_usage {
  pub use console_operating_system_linux_resource_usage::*;
}

pub mod calendar {
  pub use console_operating_system_calendar_linux::*;
  #[cfg_attr(
    dylint_lib = "explicit106_no_import_alias",
    expect(
      explicit106_no_import_alias,
      reason = "retain the public calendar::LinuxClock constructor for callers of the Linux facade"
    )
  )]
  pub use console_operating_system_wall_clock_linux::LinuxWallClock as LinuxClock;
  pub use console_operating_system_wall_clock_local::from_system_time;
}

pub mod wall_clock {
  pub use console_operating_system_wall_clock_linux::LinuxWallClock;
}

#[cfg(feature = "camera")]
pub mod camera;
pub mod configuration;

pub mod descriptor_wait {
  pub use console_operating_system_linux_descriptor_polling::{
    LocalPolling, Polling, Readiness, Wake, wait,
  };
  pub use rustix::event::{PollFd, PollFlags};
}

#[cfg(feature = "direct-display")]
pub use console_operating_system_linux_display::display;
pub mod events;

pub mod file_changes {
  pub use console_operating_system_file_watching_linux::{
    Directories, Listening, LocalWatches, NoticeBuffer, TreeWatch, WatchRound,
  };
}

pub mod files;
pub mod gio;
#[cfg(feature = "kms")]
pub use console_operating_system_linux_display::kms;
#[cfg(feature = "vulkan-display")]
pub use console_operating_system_linux_display::vulkan;
pub mod mounts;
pub mod notification;
pub mod processes;

pub mod program_lifetime {
  pub use console_core_processes::pipe::{
    LocalPipes, PipeReady, PipeService, TimedPipe, TimedReadPipe, TimedReader,
  };
  pub use console_operating_system_process_supervision_local::{
    BoundToParent, Forked, LocalSignals, LocalStopControls, ProcessIdentity, ProcessSignals,
    StopControls, StopSocket, alongside, forked, interrupt_and_wait, read_line_until, signal,
    stop_and_wait,
  };
  pub use console_program_lifetime::{Children, LocalChildren};
  pub use console_waiting::clock::{LiveClock, SystemMonotonicClock};
}

pub mod program_runtime;
pub mod screen_capture;
pub mod systemd;
pub mod timer;
