//! Hyprland's compositor-side color transform protocol.

use console_wayland::wayland_client;
use wayland_client::protocol::wl_output;

pub mod __interfaces {
  use super::wayland_client::protocol::__interfaces::{WL_OUTPUT_INTERFACE, wl_output_interface};
  use crate::scanner::wayland_backend;

  wayland_scanner::generate_interfaces!("protocols/hyprland-ctm-control-v1.xml");
}

use self::__interfaces::HYPRLAND_CTM_CONTROL_MANAGER_V1_INTERFACE;

wayland_scanner::generate_client_code!("protocols/hyprland-ctm-control-v1.xml");
