//! Cursor surfaces belong to the client with pointer focus.

use super::{
  Desktop, Picture, PictureRevision, PictureRoot, Presence, Rejected, Role, SceneChange,
  output::Display,
};
use crate::desktop::session_lock::LockStatus;
use crate::presentation::Cursor;
use console_compositor_core::input::{Input, Press, Scroll, Touch};
use console_compositor_cursor::{CursorEffect, Motion, NORMAL, Scale};
use console_compositor_wayland_seat::{CursorSelection, SelectionAccess};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{whole_i32, whole_u32};
use console_core_time::Duration;
use console_operating_system::wayland::server::Resource;
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::protocol::{wl_pointer, wl_surface};

pub(super) struct Magnification {
  pending: Motion,
  effect: CursorEffect,
  pub(super) scale: Scale,
}

impl Default for Magnification {
  fn default() -> Self {
    Self {
      pending: Motion::default(),
      effect: CursorEffect::default(),
      scale: NORMAL,
    }
  }
}

impl Magnification {
  fn area(
    &self,
    at: Point<i32>,
    hotspot: Point<i32>,
    size: Size<i32>,
  ) -> Result<Rectangle<i32>, Never> {
    let scale = |value| whole_i32(f64::from(value) * self.scale.0);
    let Ok(x) = scale(hotspot.x);
    let Ok(y) = scale(hotspot.y);
    let Ok(origin) = super::subtract(at, Point { x, y });
    let Ok(width) = scale(size.width);
    let Ok(height) = scale(size.height);
    Ok(Rectangle {
      origin,
      size: Size { width, height },
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuiltinCursor {
  pub at: Point<i32>,
  pub pixels: Size<u32>,
}

#[derive(Clone, Copy)]
pub enum CursorImage<'desktop> {
  Hidden,
  Default(BuiltinCursor),
  Themed(
    Rectangle<i32>,
    &'desktop console_compositor_wayland_buffers::Frame,
  ),
  Surface(Picture<'desktop>),
}

#[derive(Debug, PartialEq)]
pub(super) enum CursorRevision {
  Hidden,
  Default(BuiltinCursor),
  Themed(Rectangle<i32>),
  Surface(PictureRevision),
}

impl CursorImage<'_> {
  pub(super) fn revision(self) -> Result<CursorRevision, Never> {
    Ok(match self {
      Self::Hidden => CursorRevision::Hidden,
      Self::Default(arrow) => CursorRevision::Default(arrow),
      Self::Themed(area, _) => CursorRevision::Themed(area),
      Self::Surface(picture) => CursorRevision::Surface(PictureRevision {
        surface: picture.surface.id(),
        revision: picture.revision,
        area: picture.area,
        transform: picture.transform,
        source: picture.source,
        border: None,
        buffer_size: picture.frame.size,
        damage: None,
      }),
    })
  }
}

impl CursorRevision {
  pub(super) fn surface(&self) -> Result<Option<&ObjectId>, Never> {
    Ok(match self {
      Self::Surface(picture) => Some(&picture.surface),
      Self::Hidden | Self::Default(..) | Self::Themed(_) => None,
    })
  }
}

impl Desktop {
  #[doc = "Touch hides the image while preserving pointer position, focus, grabs and client selection."]
  pub(super) fn update_cursor_visibility(&mut self, input: Input<u16, u16>) -> Result<(), Never> {
    let next = match input {
      Input::Touch(Touch::Down { .. }) => Cursor::Hidden,
      Input::PointerAt(_)
      | Input::PointerBy(_)
      | Input::RelativeMotion(_)
      | Input::Button {
        press: Press::Down, ..
      }
      | Input::Scroll(Scroll::Finger { .. } | Scroll::Steps(_) | Scroll::Distance { .. }) => {
        Cursor::Visible
      }
      Input::Touch(Touch::Up(_) | Touch::Motion { .. } | Touch::Cancel { .. } | Touch::Frame)
      | Input::Scroll(Scroll::FingerStop(_))
      | Input::Button {
        press: Press::Up, ..
      }
      | Input::Key { .. }
      | Input::KeyboardEntered
      | Input::KeyboardLeft
      | Input::PointerLeft => return Ok(()),
    };

    match (self.cursor_visibility, next) {
      (Cursor::Visible, Cursor::Hidden) => self.magnification = Magnification::default(),
      (Cursor::Hidden, Cursor::Visible) => {}
      (Cursor::Visible, Cursor::Visible) | (Cursor::Hidden, Cursor::Hidden) => return Ok(()),
    }

    self.cursor_visibility = next;
    self.cursor_moved()
  }

  #[doc = "Measure input after clipping and constraints. Restored cursor hints bypass this path."]
  pub(super) fn move_pointer(&mut self, at: Point<i32>, time: u32) -> Result<(), Never> {
    let Ok(before) = self.cursor();
    let Ok(()) = self.pointer_at(at, time);
    let Ok(after) = self.cursor();

    match (before, after) {
      (Some(from), Some(to)) => self.magnification.pending.record(from, to),
      (None, None | Some(_)) | (Some(_), None) => Ok(()),
    }
  }

  pub fn advance_cursor(&mut self, now: Duration) -> Result<(), Never> {
    let motion = core::mem::take(&mut self.magnification.pending);
    let Ok(draw) = self.magnification.effect.advance(now, motion);

    match draw {
      Some(scale) => {
        self.magnification.scale = scale;
        self.cursor_moved()
      }
      None => Ok(()),
    }
  }

  pub fn cursor_delay(&self, now: Duration) -> Result<Option<Duration>, Never> {
    self.magnification.effect.remaining(now)
  }

  pub(crate) fn set_pointer_cursor(
    &mut self,
    pointer: &wl_pointer::WlPointer,
    serial: u32,
    surface: Option<&wl_surface::WlSurface>,
    hotspot: Point<i32>,
  ) -> Result<(), Rejected> {
    let Ok(access) = self.set_access(pointer, serial);

    match access {
      SelectionAccess::Denied => return Ok(()),
      SelectionAccess::Granted => {}
    }

    let cursor = self.set_surface(surface, hotspot)?;

    match &mut self.seat {
      Some(seat) => {
        let Ok(()) = seat.update_cursor(cursor);
        let Ok(()) = self.request_repaint();
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn set_access(
    &mut self,
    pointer: &wl_pointer::WlPointer,
    serial: u32,
  ) -> Result<SelectionAccess, Never> {
    Ok(match &self.seat {
      Some(seat) => {
        let Ok(access) = seat.cursor_access(pointer, serial);
        access
      }
      None => SelectionAccess::Denied,
    })
  }

  fn set_surface(
    &mut self,
    surface: Option<&wl_surface::WlSurface>,
    hotspot: Point<i32>,
  ) -> Result<CursorSelection, Rejected> {
    Ok(match surface {
      Some(surface_2) => {
        let id = surface_2.id();
        let slot = self.surface(id.clone())?;

        match slot.role {
          Role::Unassigned | Role::Cursor(_) => slot.role = Role::Cursor(hotspot),
          Role::Toplevel
          | Role::Popup
          | Role::Layer
          | Role::Lock
          | Role::DragIcon(_)
          | Role::Subsurface(_) => return Err(Rejected::Role),
        }

        CursorSelection::Surface(id)
      }
      None => CursorSelection::Hidden,
    })
  }

  pub(super) fn cursor_moved(&mut self) -> Result<(), Never> {
    let Ok(icon) = self.clipboard.drag_icon();
    let Ok(cursor) = self
      .seat
      .as_ref()
      .map(|seat| seat.pointer_cursor())
      .transpose();
    let change = match (icon, cursor) {
      (Some(_), _) | (_, Some(CursorSelection::Surface(_))) => SceneChange::Visibility,
      (None, None | Some(CursorSelection::Default | CursorSelection::Hidden)) => {
        SceneChange::Pixels
      }
    };
    let Ok(()) = self.change.accumulate(change);

    Ok(())
  }

  #[cfg(feature = "kms")]
  pub(crate) fn primary_cursor(
    &self,
    display: Display,
    cursor: crate::presentation::Cursor,
  ) -> Result<CursorImage<'_>, Never> {
    match cursor {
      crate::presentation::Cursor::Visible => self.cursor_image_on(display),
      crate::presentation::Cursor::Hidden => Ok(CursorImage::Hidden),
    }
  }

  pub(crate) fn cursor_image_on(&self, display: Display) -> Result<CursorImage<'_>, Never> {
    let Ok(at) = self.cursor_on(display);
    let at_2 = match (self.cursor_visibility, at) {
      (Cursor::Visible, Some(position)) => position,
      (Cursor::Hidden, _) | (Cursor::Visible, None) => return Ok(CursorImage::Hidden),
    };

    self.cursor_image_on_lock_status(display, at_2)
  }

  fn cursor_image_on_lock_status(
    &self,
    display: Display,
    at_2: Point<i32>,
  ) -> Result<CursorImage<'_>, Never> {
    match self.lock_status() {
      Ok(LockStatus::Unlocked) => {}
      Ok(LockStatus::Locked) => {
        let Ok(lock) = self.lock_picture_on(display.id);
        let root = self.seat.as_ref().and_then(|seat| {
          let Ok(pointer_root) = seat.pointer_root();

          pointer_root
        });

        let at_lock = lock
          .zip(root)
          .is_some_and(|(picture, pointer_root)| picture.surface == pointer_root);

        match Presence::from(at_lock) {
          Presence::Present => {}
          Presence::Absent => return self.arrow_at(at_2),
        }
      }
    }

    self.cursor_image(at_2)
  }

  fn arrow_at(&self, at: Point<i32>) -> Result<CursorImage<'_>, Never> {
    let arrow = match &self.arrow {
      Some(arrow) => arrow,
      None => {
        let size = crate::presentation::DEFAULT_CURSOR_SIZE;
        let scale = self.magnification.scale.0;
        let Ok(width) = whole_u32(f64::from(size.width) * scale);
        let Ok(height) = whole_u32(f64::from(size.height) * scale);
        return Ok(CursorImage::Default(BuiltinCursor {
          at,
          pixels: Size { width, height },
        }));
      }
    };
    let Ok(width) = console_core_number_conversion::fitted(arrow.frame.size.width);
    let Ok(height) = console_core_number_conversion::fitted(arrow.frame.size.height);
    let Ok(area) = self
      .magnification
      .area(at, arrow.hotspot, Size { width, height });
    Ok(CursorImage::Themed(area, &arrow.frame))
  }

  pub(super) fn cursor_image(&self, at: Point<i32>) -> Result<CursorImage<'_>, Never> {
    let Ok(constraint) = self.constraints.mode();

    match (self.cursor_visibility, constraint) {
      (Cursor::Hidden, _) | (Cursor::Visible, Some(super::pointer_constraints::Mode::Lock)) => {
        return Ok(CursorImage::Hidden);
      }
      (Cursor::Visible, Some(super::pointer_constraints::Mode::Confine) | None) => {}
    }

    let selection = self.seat.as_ref().map(|seat| {
      let Ok(cursor) = seat.pointer_cursor();
      cursor
    });

    let id = match selection {
      Some(CursorSelection::Surface(id)) => id,
      Some(CursorSelection::Hidden) => return Ok(CursorImage::Hidden),
      Some(CursorSelection::Default) | None => return self.arrow_at(at),
    };
    self.cursor_image_surface_ref(at, id)
  }

  fn cursor_image_surface_ref(
    &self,
    at: Point<i32>,
    id: &ObjectId,
  ) -> Result<CursorImage<'_>, Never> {
    let Ok(surface) = self.surface_ref(id);
    let (slot, hotspot, frame) = match surface {
      Some(slot) => match (&slot.role, &slot.frame) {
        (Role::Cursor(hotspot), Some(frame)) => (slot, *hotspot, frame),
        _ => return Ok(CursorImage::Hidden),
      },
      None => return self.arrow_at(at),
    };
    let Ok(size) = slot.view.size(frame);
    let Ok(area) = self.magnification.area(at, hotspot, size);
    let Ok(source) = slot.view.view.pixels(slot.view.scale);

    Ok(CursorImage::Surface(Picture {
      area,
      frame,
      transform: slot.view.transform,
      source,
      border: None,
      surface: &slot.wire,
      root: PictureRoot::Surface(&slot.wire),
      revision: slot.revision,
    }))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::desktop::OUTPUT;
  use console_compositor_core::input::{Axis, TouchId};
  use console_input_event_devices::keys::KeyCode;

  #[test]
  fn touch_hides_the_image_until_pointer_activity_without_warping_the_pointer() {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(()) = desktop.use_host_seat();
    let Ok(display) = desktop.primary_display();
    let at = Point { x: 21, y: 30 };
    let Ok(()) = desktop.input(Input::PointerAt(at), 0);
    let id = TouchId {
      device: 1,
      contact: 0,
    };

    for resume in [
      Input::PointerAt(at),
      Input::Button {
        code: KeyCode::BTN_LEFT.0,
        press: Press::Down,
      },
      Input::Scroll(Scroll::Steps(Point { x: 0, y: 1 })),
    ] {
      for input in [
        Input::Touch(Touch::Down {
          id,
          at: Point { x: 430.0, y: 58.0 },
        }),
        Input::Touch(Touch::Frame),
        Input::Scroll(Scroll::FingerStop(Axis::Vertical)),
        Input::Touch(Touch::Up(id)),
      ] {
        let Ok(()) = desktop.input(input, 1);
        assert!(matches!(
          desktop.cursor_image_on(display),
          Ok(CursorImage::Hidden)
        ));
        assert_eq!(desktop.cursor(), Ok(Some(at)));
      }

      let Ok(()) = desktop.input(resume, 2);
      assert!(matches!(
        desktop.cursor_image_on(display),
        Ok(CursorImage::Default(_))
      ));
      let Ok(()) = desktop.input(
        Input::Button {
          code: KeyCode::BTN_LEFT.0,
          press: Press::Up,
        },
        3,
      );
    }
  }
}
