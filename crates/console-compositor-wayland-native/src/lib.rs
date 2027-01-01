//! Linux framebuffer, modesetting and physical input for the Wayland desktop.
#![forbid(unsafe_code)]

mod input;
mod native;
#[cfg(feature = "kms")]
mod native_kms;

use console_compositor_wayland_desktop::time;
pub use native::Native;
#[cfg(feature = "kms")]
pub use native_kms::NativeKms;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
  Continue,
  Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wakeup {
  #[default]
  General,
  Interactive,
  #[cfg(feature = "kms")]
  RenderOnly,
}
