//! Client bindings for Hyprland's session lock notifications.

use console_wayland::wayland_client;

pub mod __interfaces {
  use crate::scanner::wayland_backend;

  wayland_scanner::generate_interfaces!("protocols/hyprland-lock-notify-v1.xml");
}

use self::__interfaces::{
  HYPRLAND_LOCK_NOTIFICATION_V1_INTERFACE, HYPRLAND_LOCK_NOTIFIER_V1_INTERFACE,
};

wayland_scanner::generate_client_code!("protocols/hyprland-lock-notify-v1.xml");
