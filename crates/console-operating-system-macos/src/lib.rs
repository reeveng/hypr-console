//! macOS adapters for the Console desktop contracts.

#![cfg(target_os = "macos")]

pub mod desktop_appearance;

pub mod files {
  pub use console_operating_system_macos_files::*;
}
