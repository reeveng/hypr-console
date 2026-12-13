//! Wire state for XDG popups. Positioning and the configure handshake
//! are supplied by the portable compositor core.

use crate::desktop::Desktop;
use crate::protocol::unsupported_request;
use console_compositor_core::popup;
use console_compositor_core::popup::{
  Adjustment, Adjustments, Alignment, Edge, Phase, Positioner,
};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_wayland::protocols::xdg::shell::server::{
  xdg_popup, xdg_positioner, xdg_surface, xdg_wm_base,
};
use console_wayland::server::backend::{ClientId, ObjectId};
use console_wayland::server::protocol::wl_surface;
use console_wayland::server::{Client, DataInit, Dispatch, DisplayHandle, Resource, WEnum};
use std::collections::HashMap;

pub struct Shell {
  pub surface: wl_surface::WlSurface,
  pub base: xdg_wm_base::XdgWmBase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Grab {
  Passive,
  Active,
}

pub(crate) enum PopupChildren {
  Present,
  Absent,
}

impl From<bool> for PopupChildren {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupContainment {
  Inside,
  Outside,
}

impl From<bool> for PopupContainment {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

pub struct Popup {
  pub surface: wl_surface::WlSurface,
  pub shell: xdg_surface::XdgSurface,
  pub wire: xdg_popup::XdgPopup,
  pub parent: ObjectId,
  pub root: ObjectId,
  pub positioner: Positioning,
  pub reposition: Option<u32>,
  pub phase: Phase,
  pub grab: Grab,
}

impl Popup {
  pub fn advance(&mut self, request: popup::Request) -> Result<Option<popup::Effect>, Never> {
    let Ok(next) = popup::Popup::handle(self.phase, request);
    self.phase = next.state;

    Ok(next.effect)
  }
}

#[derive(Clone, Copy)]
pub struct Positioning {
  pub rules: Positioner,
  pub mode: PositioningMode,
}

#[derive(Clone, Copy, Default)]
pub enum PositioningMode {
  #[default]
  Fixed,
  Reactive,
}

#[derive(Default)]
struct Draft {
  size: Option<Size<i32>>,
  anchor: Option<Rectangle<i32>>,
  offset: Point<i32>,
  horizontal: Alignment,
  vertical: Alignment,
  mode: PositioningMode,
}

impl Draft {
  fn make_reactive(&mut self) -> Result<(), Never> {
    self.mode = PositioningMode::Reactive;

    Ok(())
  }
}

#[derive(Debug)]
pub enum DraftError {
  Incomplete,
  Unavailable,
}

#[derive(Default)]
pub(crate) struct Positioners(HashMap<ObjectId, Draft>);

impl Positioners {
  pub(crate) fn register(
    &mut self,
    resource: &xdg_positioner::XdgPositioner,
  ) -> Result<(), Never> {
    let _previous = self.0.insert(resource.id(), Draft::default());

    Ok(())
  }

  pub(crate) fn positioning(
    &self,
    resource: &xdg_positioner::XdgPositioner,
  ) -> Result<Positioning, DraftError> {
    let draft = self.0.get(&resource.id()).ok_or(DraftError::Unavailable)?;
    let size = draft.size.ok_or(DraftError::Incomplete)?;
    let anchor = draft.anchor.ok_or(DraftError::Incomplete)?;

    Ok(Positioning {
      rules: Positioner {
        size,
        anchor,
        offset: draft.offset,
        horizontal: draft.horizontal,
        vertical: draft.vertical,
      },
      mode: draft.mode,
    })
  }
}

impl Dispatch<xdg_positioner::XdgPositioner, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    _: &Client,
    wire: &xdg_positioner::XdgPositioner,
    request: xdg_positioner::Request,
    _: &(),
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use xdg_positioner::{
      REQ_DESTROY_SINCE, REQ_SET_ANCHOR_RECT_SINCE, REQ_SET_ANCHOR_SINCE,
      REQ_SET_CONSTRAINT_ADJUSTMENT_SINCE, REQ_SET_GRAVITY_SINCE, REQ_SET_OFFSET_SINCE,
      REQ_SET_PARENT_CONFIGURE_SINCE, REQ_SET_PARENT_SIZE_SINCE, REQ_SET_REACTIVE_SINCE,
      REQ_SET_SIZE_SINCE, Request,
    };

    let draft = match desktop.positioners.0.get_mut(&wire.id()) {
      Some(draft) => draft,
      None => {
        wire.post_error(
          xdg_positioner::Error::InvalidInput,
          "positioner unavailable",
        );
        return;
      }
    };

    let opcode = request.opcode();

    match (wire.version(), request) {
      (
        REQ_SET_SIZE_SINCE..,
        Request::SetSize {
          width: width @ 1..,
          height: height @ 1..,
        },
      ) => {
        draft.size = Some(Size { width, height });
      }
      (
        REQ_SET_ANCHOR_RECT_SINCE..,
        Request::SetAnchorRect {
          x,
          y,
          width: width @ 0..,
          height: height @ 0..,
        },
      ) => {
        draft.anchor = Some(Rectangle {
          origin: Point { x, y },
          size: Size { width, height },
        });
      }
      (
        REQ_SET_ANCHOR_SINCE..,
        Request::SetAnchor {
          anchor: WEnum::Value(anchor),
        },
      ) => {
        let Ok((horizontal, vertical)) = anchor_edges(anchor);
        draft.horizontal.anchor = horizontal;
        draft.vertical.anchor = vertical;
      }
      (
        REQ_SET_GRAVITY_SINCE..,
        Request::SetGravity {
          gravity: WEnum::Value(gravity),
        },
      ) => {
        let Ok((horizontal, vertical)) = gravity_edges(gravity);
        draft.horizontal.gravity = horizontal;
        draft.vertical.gravity = vertical;
      }
      (REQ_SET_OFFSET_SINCE.., Request::SetOffset { x, y }) => draft.offset = Point { x, y },
      (REQ_SET_REACTIVE_SINCE.., Request::SetReactive) => {
        let Ok(()) = draft.make_reactive();
      }
      (
        REQ_SET_CONSTRAINT_ADJUSTMENT_SINCE..,
        Request::SetConstraintAdjustment {
          constraint_adjustment,
        },
      ) => {
        let adjustments = match constraint_adjustment {
          WEnum::Value(known) => known,
          WEnum::Unknown(_unrecognized_adjustment) => {
            wire.post_error(
              xdg_positioner::Error::InvalidInput,
              "unknown popup constraint",
            );
            return;
          }
        };

        let Ok(horizontal) = Adjustments::from_rules(
          [
            adjustments
              .contains(xdg_positioner::ConstraintAdjustment::FlipX)
              .then_some(Adjustment::Flip),
            adjustments
              .contains(xdg_positioner::ConstraintAdjustment::SlideX)
              .then_some(Adjustment::Slide),
            adjustments
              .contains(xdg_positioner::ConstraintAdjustment::ResizeX)
              .then_some(Adjustment::Resize),
          ]
          .into_iter()
          .flatten(),
        );
        let Ok(vertical) = Adjustments::from_rules(
          [
            adjustments
              .contains(xdg_positioner::ConstraintAdjustment::FlipY)
              .then_some(Adjustment::Flip),
            adjustments
              .contains(xdg_positioner::ConstraintAdjustment::SlideY)
              .then_some(Adjustment::Slide),
            adjustments
              .contains(xdg_positioner::ConstraintAdjustment::ResizeY)
              .then_some(Adjustment::Resize),
          ]
          .into_iter()
          .flatten(),
        );
        draft.horizontal.adjustments = horizontal;
        draft.vertical.adjustments = vertical;
      }
      (REQ_SET_SIZE_SINCE.., Request::SetSize { .. })
      | (REQ_SET_ANCHOR_RECT_SINCE.., Request::SetAnchorRect { .. })
      | (REQ_SET_ANCHOR_SINCE.., Request::SetAnchor { .. })
      | (REQ_SET_GRAVITY_SINCE.., Request::SetGravity { .. }) => {
        wire.post_error(
          xdg_positioner::Error::InvalidInput,
          "invalid popup positioner",
        );
      }
      (REQ_DESTROY_SINCE.., Request::Destroy)
      | (REQ_SET_PARENT_SIZE_SINCE.., Request::SetParentSize { .. })
      | (REQ_SET_PARENT_CONFIGURE_SINCE.., Request::SetParentConfigure { .. }) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }
  }

  fn destroyed(desktop: &mut Self, _: ClientId, wire: &xdg_positioner::XdgPositioner, _: &()) {
    let _removed = desktop.positioners.0.remove(&wire.id());
  }
}

#[cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  expect(
    explicit016_no_wildcard_arm,
    reason = "the non-exhaustive protocol values use centered positioning for unrecognized directions"
  )
)]
fn anchor_edges(anchor: xdg_positioner::Anchor) -> Result<(Edge, Edge), Never> {
  use xdg_positioner::Anchor::*;
  Ok(match anchor {
    TopLeft => (Edge::Start, Edge::Start),
    TopRight => (Edge::End, Edge::Start),
    BottomLeft => (Edge::Start, Edge::End),
    BottomRight => (Edge::End, Edge::End),
    Left => (Edge::Start, Edge::Center),
    Right => (Edge::End, Edge::Center),
    Top => (Edge::Center, Edge::Start),
    Bottom => (Edge::Center, Edge::End),
    None => (Edge::Center, Edge::Center),
    _ => (Edge::Center, Edge::Center),
  })
}

#[cfg_attr(
  dylint_lib = "explicit016_no_wildcard_arm",
  expect(
    explicit016_no_wildcard_arm,
    reason = "the non-exhaustive protocol values use centered positioning for unrecognized directions"
  )
)]
fn gravity_edges(gravity: xdg_positioner::Gravity) -> Result<(Edge, Edge), Never> {
  use xdg_positioner::Gravity::*;
  Ok(match gravity {
    TopLeft => (Edge::Start, Edge::Start),
    TopRight => (Edge::End, Edge::Start),
    BottomLeft => (Edge::Start, Edge::End),
    BottomRight => (Edge::End, Edge::End),
    Left => (Edge::Start, Edge::Center),
    Right => (Edge::End, Edge::Center),
    Top => (Edge::Center, Edge::Start),
    Bottom => (Edge::Center, Edge::End),
    None => (Edge::Center, Edge::Center),
    _ => (Edge::Center, Edge::Center),
  })
}

impl Dispatch<xdg_popup::XdgPopup, Shell> for Desktop {
  fn request(
    desktop: &mut Self,
    _: &Client,
    wire: &xdg_popup::XdgPopup,
    request: xdg_popup::Request,
    shell: &Shell,
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
    use xdg_popup::{REQ_DESTROY_SINCE, REQ_GRAB_SINCE, REQ_REPOSITION_SINCE, Request};

    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_GRAB_SINCE.., Request::Grab { seat, serial }) => {
        let Ok(()) = desktop.grab_popup(wire, shell, &seat, serial);
      }
      (
        REQ_REPOSITION_SINCE..,
        Request::Reposition {
          positioner: rules,
          token,
        },
      ) => match desktop.positioners.positioning(&rules) {
        Ok(positioning) => {
          let Ok(()) = desktop.request_popup_reposition(wire, positioning, token);
        }
        Err(DraftError::Incomplete | DraftError::Unavailable) => shell.base.post_error(
          xdg_wm_base::Error::InvalidPositioner,
          "popup reposition requires a complete positioner",
        ),
      },
      (REQ_DESTROY_SINCE.., Request::Destroy) => {
        let Ok(children) = desktop.popup_children(&shell.surface.id());

        match children {
          PopupChildren::Present => shell.base.post_error(
            xdg_wm_base::Error::NotTheTopmostPopup,
            "destroy popups in reverse order",
          ),
          PopupChildren::Absent => {}
        }
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }
  }

  fn destroyed(desktop: &mut Self, _: ClientId, wire: &xdg_popup::XdgPopup, _: &Shell) {
    let Ok(()) = desktop.forget_popup(wire.id());
  }
}
