//! Hyprland's compositor-side color transform protocol.

#![forbid(unsafe_code)]

use wayland_client::protocol::wl_output;

use wayland_client;
pub mod __interfaces {
  use wayland_client::protocol::__interfaces::{WL_OUTPUT_INTERFACE, wl_output_interface};
  use wayland_client::backend as wayland_backend;

  wayland_scanner::generate_interfaces!("protocols/hyprland-ctm-control-v1.xml");
}

use self::__interfaces::HYPRLAND_CTM_CONTROL_MANAGER_V1_INTERFACE;

wayland_scanner::generate_client_code!("protocols/hyprland-ctm-control-v1.xml");
