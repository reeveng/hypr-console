//! Wayland client dispatch, desktop state and scene presentation.
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::Duration;
use console_operating_system::wayland::server::backend::ClientData;

mod clipboard;
pub mod controller;
pub mod cursor_theme;
pub mod desktop;
pub mod graphics_buffers;
mod idle;
mod image_capture;
mod layer_shell;
mod nested_input;
mod popup;
pub mod presentation;
pub mod protocol;
mod region;
mod screencopy;
pub mod seat;
mod subsurface;
pub mod theme;
mod workspace_spec;

struct Peer {
  pid: i32,
  connection: std::os::unix::net::UnixStream,
}

impl ClientData for Peer {}

pub fn time(elapsed: Duration) -> Result<u32, Never> {
  const WIRE_CYCLE: u128 = 1 << u32::BITS;
  fitted(elapsed.as_millis().wrapping_rem(WIRE_CYCLE))
}
