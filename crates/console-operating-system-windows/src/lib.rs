//! Windows adapters for the Console desktop contracts.

#![cfg(windows)]

pub mod desktop_appearance;

pub mod files {
  pub use console_operating_system_windows_files::*;
}
