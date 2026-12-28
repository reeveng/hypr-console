//! Domain requests this compositor reads from Wayland's open protocol enums.

#![cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  allow(
    explicit016_no_wildcard_arm,
    reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the requests this version of the protocol has not heard of; the conversion names every request this compositor acts on and answers Other for the rest"
  )
)]

use console_core_never::Never;
use wayland_protocols::wp::viewporter::server::{wp_viewport, wp_viewporter};
use wayland_server::New;
use wayland_server::protocol::wl_surface;

pub enum Viewporter {
  GetViewport {
    id: New<wp_viewport::WpViewport>,
    surface: wl_surface::WlSurface,
  },
  Other,
}

pub enum Viewport {
  Destroy,
  SetSource {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
  },
  SetDestination {
    width: i32,
    height: i32,
  },
  Other,
}

pub fn viewporter(request: wp_viewporter::Request) -> Result<Viewporter, Never> {
  Ok(match request {
    wp_viewporter::Request::Destroy => Viewporter::Other,
    wp_viewporter::Request::GetViewport { id, surface } => {
      Viewporter::GetViewport { id, surface }
    }
    _ => Viewporter::Other,
  })
}

pub fn viewport(request: wp_viewport::Request) -> Result<Viewport, Never> {
  Ok(match request {
    wp_viewport::Request::Destroy => Viewport::Destroy,
    wp_viewport::Request::SetSource {
      x,
      y,
      width,
      height,
    } => Viewport::SetSource {
      x,
      y,
      width,
      height,
    },
    wp_viewport::Request::SetDestination { width, height } => {
      Viewport::SetDestination { width, height }
    }
    _ => Viewport::Other,
  })
}
