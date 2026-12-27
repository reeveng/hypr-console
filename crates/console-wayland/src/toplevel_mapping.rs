//! Which Hyprland window a listed toplevel is.
//!
//! `ext-foreign-toplevel-list` names a window with an identifier the
//! compositor made up for it, and every move and close this overview asks for
//! names the window by its Hyprland address. Hyprland answers the one from the
//! other with its own protocol. The scanner generates the client types from
//! the XML shipped with this adapter.

use crate::{protocols, protocols_wlr};
use protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1;
use protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1;

use wayland_client;

pub mod __interfaces {
  use super::{protocols, protocols_wlr};

  mod wayland_backend {
    pub use wayland_client::backend::*;
  }

  use protocols::ext::foreign_toplevel_list::v1::client::__interfaces::{
    EXT_FOREIGN_TOPLEVEL_HANDLE_V1_INTERFACE, ext_foreign_toplevel_handle_v1_interface,
  };
  use protocols_wlr::foreign_toplevel::v1::client::__interfaces::{
    ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_INTERFACE, zwlr_foreign_toplevel_handle_v1_interface,
  };

  wayland_scanner::generate_interfaces!("protocols/hyprland-toplevel-mapping-v1.xml");
}

use self::__interfaces::{
  HYPRLAND_TOPLEVEL_MAPPING_MANAGER_V1_INTERFACE,
  HYPRLAND_TOPLEVEL_WINDOW_MAPPING_HANDLE_V1_INTERFACE,
};

wayland_scanner::generate_client_code!("protocols/hyprland-toplevel-mapping-v1.xml");
