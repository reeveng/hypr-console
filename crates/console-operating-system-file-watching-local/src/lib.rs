//! Select the host file watching provider. Linux currently supplies one.

#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
pub use console_operating_system_file_watching_linux::{
  Directories, LocalWatches, TreeWatch, WatchControl, WatchRound,
};
