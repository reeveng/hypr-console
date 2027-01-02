//! Layer-shell requests and placement on the compositor's single output.

use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::output::OutputId;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
pub use console_operating_system::wayland::protocols_wlr::layer_shell::v1::server::zwlr_layer_shell_v1;
use console_operating_system::wayland::protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1;
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::protocol::wl_surface::WlSurface;
use console_operating_system::wayland::server::{DisplayHandle, Resource, WEnum};
use std::cmp::Ordering;
use zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1};
use zwlr_layer_surface_v1::{Anchor, Error, KeyboardInteractivity, ZwlrLayerSurfaceV1};

pub const FRONT_TO_BACK: [Layer; 4] =
  [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Margins {
  top: i32,
  right: i32,
  bottom: i32,
  left: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Settings {
  pub layer: Layer,
  pub keyboard: KeyboardInteractivity,
  size: Size<u32>,
  anchor: Anchor,
  margins: Margins,
  zone: i32,
  edge: Option<Anchor>,
}

#[derive(Clone, Copy)]
enum Edge {
  Top,
  Bottom,
  Left,
  Right,
}

pub(crate) struct Reservation {
  side: Edge,
  zone: i32,
  margin: i32,
}

pub struct LayerSurface {
  pub wire: ZwlrLayerSurfaceV1,
  pub surface: WlSurface,
  pub output: OutputId,
  pub namespace: String,
  initial_layer: Layer,
  pending: Settings,
  current: Settings,
  pub area: Rectangle<i32>,
  phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Configure {
  serial: u32,
  size: Size<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
  Dormant,
  Initial,
  Configuring(Configure),
  Ready(Size<i32>),
  Resizing(Configure),
}

impl Phase {
  fn place(&mut self, offered: Configure) -> Result<Option<Configure>, Never> {
    let next = match *self {
      Self::Dormant | Self::Configuring(_) | Self::Resizing(_) => return Ok(None),
      Self::Initial => Self::Configuring(offered),
      Self::Ready(size) => {
        let current = (size.width, size.height);
        let requested = (offered.size.width, offered.size.height);

        match current.cmp(&requested) {
          Ordering::Equal => return Ok(None),
          Ordering::Less | Ordering::Greater => Self::Resizing(offered),
        }
      }
    };
    *self = next;
    Ok(Some(offered))
  }

  fn acknowledge(&mut self, serial: u32) -> Result<(), Error> {
    let pending = match *self {
      Self::Configuring(configure) | Self::Resizing(configure) => configure,
      Self::Dormant | Self::Initial | Self::Ready(_) => return Err(Error::InvalidSurfaceState),
    };

    match pending.serial.cmp(&serial) {
      Ordering::Equal => {
        *self = Self::Ready(pending.size);
        Ok(())
      }
      Ordering::Less | Ordering::Greater => Err(Error::InvalidSurfaceState),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[cfg(feature = "kms")]
  impl LayerSurface {
    pub(crate) fn configure_bar(&mut self) -> Result<(), Error> {
      self.pending.anchor = Anchor::Right | Anchor::Top | Anchor::Bottom;
      self.pending.size.width = 48;
      self.pending.zone = 48;
      let _content = self.commit(Commit::Empty)?;
      Ok(())
    }

    pub(crate) fn configure_picker(&mut self) -> Result<(), Error> {
      self.pending.anchor = Anchor::Left | Anchor::Right | Anchor::Top | Anchor::Bottom;
      self.pending.keyboard = KeyboardInteractivity::Exclusive;
      let _content = self.commit(Commit::Empty)?;
      Ok(())
    }
  }

  #[test]
  fn requested_size_uses_the_extent_only_for_zero() {
    assert_eq!(Axis::place_size(0, -5), Ok(1));
    assert_eq!(Axis::place_size(0, 40), Ok(40));
    assert_eq!(Axis::place_size(72, 40), Ok(72));
    assert_eq!(Axis::place_size(u32::MAX, 40), Ok(i32::MAX));
  }

  #[test]
  fn extreme_panel_margins_preserve_the_last_workspace_pixel() {
    let mut area = Rectangle {
      origin: Point { x: -40, y: 0 },
      size: Size {
        width: 40,
        height: 24,
      },
    };
    let left = Reservation {
      side: Edge::Left,
      zone: i32::MAX,
      margin: 1,
    };
    let top = Reservation {
      side: Edge::Top,
      zone: 1,
      margin: i32::MIN,
    };
    let Ok(()) = left.apply(&mut area);
    let Ok(()) = left.apply(&mut area);
    let Ok(()) = top.apply(&mut area);
    assert_eq!(area.origin, Point { x: -1, y: 0 });
    assert_eq!(
      area.size,
      Size {
        width: 1,
        height: 24
      }
    );
  }

  #[test]
  fn an_old_acknowledgement_cannot_complete_a_resize() -> Result<(), Error> {
    let first = Configure {
      serial: 1,
      size: Size {
        width: 640,
        height: 24,
      },
    };
    let resized = Configure {
      serial: 2,
      size: Size {
        width: 800,
        height: 24,
      },
    };
    let mut phase = Phase::Initial;
    assert_eq!(phase.place(first), Ok(Some(first)));
    assert_eq!(phase.place(resized), Ok(None));
    phase.acknowledge(first.serial)?;
    assert_eq!(phase.place(resized), Ok(Some(resized)));
    assert!(matches!(
      phase.acknowledge(first.serial),
      Err(Error::InvalidSurfaceState)
    ));
    assert_eq!(phase, Phase::Resizing(resized));
    phase.acknowledge(resized.serial)?;
    assert_eq!(phase, Phase::Ready(resized.size));

    Ok(())
  }
}

#[derive(Clone, Copy)]
pub enum Commit {
  Empty,
  Buffer,
  Detach,
}

#[derive(PartialEq, Eq)]
pub enum Content {
  Retain,
  Read,
  Unmap,
}

impl LayerSurface {
  #[must_use]
  pub fn new(
    wire: ZwlrLayerSurfaceV1,
    surface: WlSurface,
    layer: Layer,
    output: OutputId,
    namespace: String,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let settings = Settings {
      layer,
      keyboard: KeyboardInteractivity::None,
      size: Size::default(),
      anchor: Anchor::empty(),
      margins: Margins::default(),
      zone: 0,
      edge: None,
    };

    Ok(Self {
      wire,
      surface,
      output,
      namespace,
      initial_layer: layer,
      pending: settings,
      current: settings,
      area: Rectangle::default(),
      phase: Phase::Dormant,
    })
  }

  #[must_use]
  pub const fn settings(&self) -> core::result::Result<Settings, console_core_never::Never> {
    Ok(self.current)
  }

  pub fn commit(&mut self, commit: Commit) -> Result<Content, Error> {
    match (self.phase, commit) {
      (Phase::Dormant | Phase::Initial | Phase::Configuring(_), Commit::Buffer) => {
        return Err(Error::InvalidSurfaceState);
      }
      (Phase::Ready(_) | Phase::Resizing(_), Commit::Detach) => {
        let layer = self.initial_layer;
        let Ok(layer_surface) = Self::new(
          self.wire.clone(),
          self.surface.clone(),
          layer,
          self.output,
          self.namespace.clone(),
        );
        *self = layer_surface;
        return Ok(Content::Unmap);
      }
      (_, Commit::Empty | Commit::Detach)
      | (Phase::Ready(_) | Phase::Resizing(_), Commit::Buffer) => {}
    }

    self.pending.validate()?;
    self.current = self.pending;

    self.commit_phase(commit)
  }

  fn commit_phase(&mut self, commit: Commit) -> Result<Content, Error> {
    match self.phase {
      Phase::Dormant => self.phase = Phase::Initial,
      Phase::Initial | Phase::Configuring(_) | Phase::Ready(_) | Phase::Resizing(_) => {}
    }

    Ok(match commit {
      Commit::Buffer => Content::Read,
      Commit::Empty | Commit::Detach => Content::Retain,
    })
  }

  pub fn place(
    &mut self,
    full: Rectangle<i32>,
    available: Rectangle<i32>,
    serial: &mut u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(place) = self.current.place(full, available);
      self.area = place;
      let Ok(pending) = self.phase.place(Configure {
        serial: serial.wrapping_add(1),
        size: self.area.size,
      });

      match pending {
        Some(configure) => {
          *serial = configure.serial;
          let Ok(width) = fitted::<i32, u32>(configure.size.width);
          let Ok(height) = fitted::<i32, u32>(configure.size.height);
          self.wire.configure(configure.serial, width, height);
        }
        None => {}
      }
    };

    Ok(())
  }

  pub fn acknowledge(&mut self, serial: u32) -> Result<(), Error> {
    self.phase.acknowledge(serial)
  }

  pub(crate) fn placement_current(&self) -> Result<Equality, Never> {
    Ok(match self.phase {
      Phase::Initial => Equality::Unequal,
      Phase::Ready(size) => Equality::from(size == self.area.size),
      Phase::Dormant | Phase::Configuring(_) | Phase::Resizing(_) => Equality::Equal,
    })
  }
}

impl Settings {
  fn validate(self) -> Result<(), Error> {
    let horizontal = Anchor::Left | Anchor::Right;
    let vertical = Anchor::Top | Anchor::Bottom;

    for (extent, anchors) in [(self.size.width, horizontal), (self.size.height, vertical)] {
      match (extent, self.anchor.contains(anchors)) {
        (0, false) => return Err(Error::InvalidSize),
        _ => {}
      }
    }

    match self.edge.reject(|edge| self.anchor.contains(*edge)) {
      Some(_edge) => Err(Error::InvalidExclusiveEdge),
      None => Ok(()),
    }
  }

  #[must_use]
  pub(crate) fn reservation(self) -> Result<Option<Reservation>, Never> {
    match self.zone {
      ..=0 => return Ok(None),
      1.. => {}
    }

    let horizontal = Anchor::Left | Anchor::Right;
    let vertical = Anchor::Top | Anchor::Bottom;
    let edges = [
      (Anchor::Top, horizontal, Edge::Top, self.margins.top),
      (
        Anchor::Bottom,
        horizontal,
        Edge::Bottom,
        self.margins.bottom,
      ),
      (Anchor::Left, vertical, Edge::Left, self.margins.left),
      (Anchor::Right, vertical, Edge::Right, self.margins.right),
    ];

    Ok(
      edges
        .into_iter()
        .find_map(|(edge, perpendicular, side, margin)| {
          let selected = match self.edge {
            Some(chosen) => chosen == edge,
            None => [edge, edge | perpendicular].contains(&self.anchor),
          };

          selected.then_some(Reservation {
            side,
            zone: self.zone,
            margin,
          })
        }),
    )
  }

  #[must_use]
  fn place(
    self,
    full: Rectangle<i32>,
    available: Rectangle<i32>,
  ) -> core::result::Result<Rectangle<i32>, console_core_never::Never> {
    let bounds = match self.zone {
      ..=-1 => full,
      _ => available,
    };
    let Ok((x, width)) = Axis {
      origin: bounds.origin.x,
      extent: bounds.size.width,
      first: self
        .anchor
        .contains(Anchor::Left)
        .then_some(self.margins.left),
      last: self
        .anchor
        .contains(Anchor::Right)
        .then_some(self.margins.right),
    }
    .place(self.size.width);
    let Ok((y, height)) = Axis {
      origin: bounds.origin.y,
      extent: bounds.size.height,
      first: self
        .anchor
        .contains(Anchor::Top)
        .then_some(self.margins.top),
      last: self
        .anchor
        .contains(Anchor::Bottom)
        .then_some(self.margins.bottom),
    }
    .place(self.size.height);

    Ok(Rectangle {
      origin: Point { x, y },
      size: Size { width, height },
    })
  }
}

struct Axis {
  origin: i32,
  extent: i32,
  first: Option<i32>,
  last: Option<i32>,
}

impl Axis {
  #[must_use]
  fn place(self, requested: u32) -> core::result::Result<(i32, i32), console_core_never::Never> {
    let start = self.origin.within_limits_add(match self.first {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    });
    let Ok(extent) = self.place_extent();
    let Ok(size) = Self::place_size(requested, extent);
    let remaining = extent.within_limits_subtract(size);
    let offset = match (self.first, self.last) {
      (Some(_), None) => 0,
      (None, Some(_)) => remaining,
      (None, None) | (Some(_), Some(_)) => remaining.wrapping_div(2),
    };

    Ok((start.within_limits_add(offset), size))
  }

  fn place_extent(&self) -> core::result::Result<i32, Never> {
    Ok(
      self
        .extent
        .within_limits_subtract(match self.first {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => 0,
        })
        .within_limits_subtract(match self.last {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => 0,
        }),
    )
  }

  fn place_size(requested: u32, extent: i32) -> core::result::Result<i32, Never> {
    match requested {
      0 => Ok(extent.clamp(1, i32::MAX)),
      1.. => fitted(requested),
    }
  }
}

impl Reservation {
  #[doc = "Clip the panel and its signed margin to the available pixels, keeping one pixel for the workspace."]
  pub(crate) fn apply(&self, area: &mut Rectangle<i32>) -> Result<(), Never> {
    let (origin, extent) = match self.side {
      Edge::Top => (Some(&mut area.origin.y), &mut area.size.height),
      Edge::Bottom => (None, &mut area.size.height),
      Edge::Left => (Some(&mut area.origin.x), &mut area.size.width),
      Edge::Right => (None, &mut area.size.width),
    };
    let limit = match extent.checked_sub(1) {
      Some(room @ 1..) => room,
      Some(..=0) | None => return Ok(()),
    };
    let reserved = match self.zone.checked_add(self.margin) {
      Some(requested) => requested.clamp(0, limit),
      None => limit,
    };
    let remaining = match extent.checked_sub(reserved) {
      Some(pixels) => pixels,
      None => return Ok(()),
    };

    match origin {
      Some(start) => {
        *start = match start.checked_add(reserved) {
          Some(position) => position,
          None => i32::MAX,
        };
      }
      None => {}
    }

    *extent = remaining;
    Ok(())
  }
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let _global = display.create_global::<Desktop, ZwlrLayerShellV1, ()>(5, ());
  };

  Ok(())
}

impl crate::protocol::SimpleGlobal for ZwlrLayerShellV1 {}

impl HandleRequest<ZwlrLayerShellV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    shell: &ZwlrLayerShellV1,
    request: zwlr_layer_shell_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwlr_layer_shell_v1::{REQ_DESTROY_SINCE, REQ_GET_LAYER_SURFACE_SINCE, Request};

    let opcode = request.opcode();

    let (id, surface, output, layer, namespace) = match (shell.version(), request) {
      (
        REQ_GET_LAYER_SURFACE_SINCE..,
        Request::GetLayerSurface {
          id,
          surface,
          output,
          layer,
          namespace,
        },
      ) => (id, surface, output, layer, namespace),
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(shell, opcode);
        return Ok(());
      }
    };
    let level = match layer {
      WEnum::Value(known_layer) => known_layer,
      WEnum::Unknown(_unrecognized_layer) => {
        shell.post_error(zwlr_layer_shell_v1::Error::InvalidLayer, "unknown layer");
        return Ok(());
      }
    };

    match state.validate_shell_surface(&surface) {
      Ok(()) => {
        let wire = data.init(id, ());
        let Ok(selected) = state.selected_output();
        let chosen = match output {
          Some(requested) => {
            let Ok(binding) = state.output_binding(&requested);
            binding.map(|entry| entry.id)
          }
          None => selected,
        };

        let display = match chosen {
          Some(matched) => matched,
          None => {
            wire.closed();
            return Ok(());
          }
        };

        let Ok(layer_surface) = LayerSurface::new(wire, surface, level, display, namespace);
        let _added = state.add_layer(layer_surface);
      }
      Err(crate::desktop::Rejected::Constructed) => shell.post_error(
        zwlr_layer_shell_v1::Error::AlreadyConstructed,
        "layer surface already has a buffer",
      ),
      Err(fault) => shell.post_error(
        zwlr_layer_shell_v1::Error::Role,
        format!("surface unavailable for a layer role: {fault:?}"),
      ),
    }

    Ok(())
  }
}

impl HandleRequest<ZwlrLayerSurfaceV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwlrLayerSurfaceV1,
    request: zwlr_layer_surface_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwlr_layer_surface_v1::Request;

    let layer = {
      let Ok(optional_layer) = state.layer_mut(&wire.id());

      match optional_layer {
        Some(matched_layer) => matched_layer,
        ::core::option::Option::None => return Ok(()),
      }
    };

    let opcode = request.opcode();
    let updated = match (request, wire.version()) {
      (Request::SetSize { width, height }, _) => {
        layer.pending.size = Size { width, height };
        Ok(())
      }
      (
        Request::SetAnchor {
          anchor: WEnum::Value(anchor),
        },
        _,
      ) => {
        layer.pending.anchor = anchor;
        Ok(())
      }
      (Request::SetAnchor { .. }, _) => Err(Error::InvalidAnchor),
      (Request::SetExclusiveZone { zone }, _) => {
        layer.pending.zone = zone;
        Ok(())
      }
      (
        Request::SetMargin {
          top,
          right,
          bottom,
          left,
        },
        _,
      ) => {
        layer.pending.margins = Margins {
          top,
          right,
          bottom,
          left,
        };
        Ok(())
      }
      (
        Request::SetKeyboardInteractivity {
          keyboard_interactivity: WEnum::Value(keyboard),
        },
        version,
      ) => Self::request_for_version(layer, keyboard, version),
      (
        Request::SetKeyboardInteractivity {
          keyboard_interactivity: WEnum::Unknown(_),
        },
        _,
      ) => Err(Error::InvalidKeyboardInteractivity),
      (
        Request::SetLayer {
          layer: WEnum::Value(level),
        },
        _,
      ) => {
        layer.pending.layer = level;
        Ok(())
      }
      (Request::SetLayer { .. }, _) => Err(Error::InvalidSurfaceState),
      (
        Request::SetExclusiveEdge {
          edge: WEnum::Value(edge),
        },
        _,
      ) => Self::request_edge(layer, edge),
      (
        Request::SetExclusiveEdge {
          edge: WEnum::Unknown(_),
        },
        _,
      ) => Err(Error::InvalidExclusiveEdge),
      (Request::AckConfigure { serial }, _) => layer.acknowledge(serial),
      (Request::GetPopup { popup }, _) => state.parent_layer_popup(&wire.id(), &popup),
      (Request::Destroy, _) => Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
        return Ok(());
      }
    };

    Self::request_wire(wire, updated)
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwlrLayerSurfaceV1,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.forget_layer(&wire.id());

    Ok(())
  }
}

impl Desktop {
  fn request_for_version(
    layer: &mut LayerSurface,
    keyboard: KeyboardInteractivity,
    version: u32,
  ) -> core::result::Result<(), Error> {
    match (keyboard, version) {
      (KeyboardInteractivity::OnDemand, ..=3) => Err(Error::InvalidKeyboardInteractivity),
      (requested, _) => {
        layer.pending.keyboard = requested;
        Ok(())
      }
    }
  }

  fn request_edge(layer: &mut LayerSurface, edge: Anchor) -> core::result::Result<(), Error> {
    match edge {
      Anchor::Top | Anchor::Right | Anchor::Bottom | Anchor::Left => {
        layer.pending.edge = Some(edge);
        Ok(())
      }
      _unsupported => Err(Error::InvalidExclusiveEdge),
    }
  }

  fn request_wire(
    wire: &ZwlrLayerSurfaceV1,
    updated: core::result::Result<(), Error>,
  ) -> Result<(), Never> {
    match updated {
      Ok(()) => {}
      Err(fault) => wire.post_error(fault, format!("invalid layer surface request: {fault:?}")),
    }

    Ok(())
  }
}
