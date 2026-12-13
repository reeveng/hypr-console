//! Linux display devices and their session lifetimes.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

#[cfg(feature = "vulkan")]
pub mod vulkan {
  pub use console_operating_system_linux_vulkan::*;
}

#[cfg(feature = "direct-display")]
pub mod display;
#[cfg(feature = "kms")]
pub mod kms;
