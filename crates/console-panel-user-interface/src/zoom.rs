//! The picture open in a panel and its current viewport.

use std::path::PathBuf;

use console_core_geometry::Size;

pub use console_panel_user_interface_layout::zoom::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Framed {
  pub of: PathBuf,
  pub zoom: Zoom,
  pub room: Size<u32>,
}
