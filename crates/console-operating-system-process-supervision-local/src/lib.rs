//! Select a process supervisor for the target operating system.

#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
pub use console_operating_system_process_supervision_linux::{
  BoundToParent, Forked, LocalSignals, LocalStopControls, LocalSupervision, ProcessIdentity,
  ProcessSignals, StopControls, StopSocket, alongside, forked, interrupt_and_wait,
  read_line_until, signal, stop_and_wait,
};
