//! Wayland setup and protocol bindings shared by Console's client and server.

#![forbid(unsafe_code)]

pub mod buffer;
pub mod heard;
#[cfg(feature = "server")]
pub mod heard_server;
pub mod key_array;
pub mod key_repeat;
#[cfg(feature = "virtual-keyboard")]
pub mod keyboard;
pub mod memory;
pub mod pointer;
pub mod registry;
pub mod scale;
#[cfg(feature = "surface")]
pub mod surface;
pub mod waiting;

pub mod idle;

pub mod client;

#[cfg(feature = "server")]
pub mod server {
  pub use wayland_server::*;
}

pub mod protocols {
  pub use wayland_protocols::*;
}

#[cfg(feature = "virtual-keyboard")]
pub mod protocols_misc {
  pub use wayland_protocols_misc::*;
}

pub mod protocols_wlr {
  pub use wayland_protocols_wlr::*;
}

pub use console_core_state_machine::portable::{Effect, run_shared};

pub trait Connections {
  fn connect(&mut self) -> Result<client::Connection, client::ConnectError>;
}

pub struct LocalWayland;

impl LocalWayland {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Connections for LocalWayland {
  fn connect(&mut self) -> Result<client::Connection, client::ConnectError> {
    client::Connection::connect_to_env()
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn connect<ConnectionService: Connections>()
-> impl Effect<client::Connection, client::ConnectError, ConnectionService> {
  ConnectionService::connect
}

#[cfg(feature = "color-transform")]
pub mod color_transform;

#[cfg(feature = "lock-notify")]
pub mod lock_notify;

#[cfg(feature = "thumbnails")]
mod toplevel_mapping;
#[cfg(feature = "thumbnails")]
pub mod thumbnails;
