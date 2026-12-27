//! Select a process supervisor for the target operating system.

#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
pub use console_operating_system_linux_process_supervision::{
  BoundToParent, Exit, Forked, LocalSignals, LocalStopControls, LocalSupervision, ProcessHandle,
  ProcessIdentity, ProcessSignals, Shutdown, StopControls, StopSocket, alongside, forked,
  read_line_until, signal, start_command_in_own_session, stop_and_wait, terminate_and_wait,
};
