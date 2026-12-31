//! Cursor surfaces belong to the client with pointer focus.

use super::{
  Desktop, Picture, PictureRevision, PictureRoot, Presence, Rejected, Role, SceneChange,
  output::Display,
};
use crate::desktop::session_lock::LockStatus;
use crate::seat::{CursorSelection, SelectionAccess};
use console_core_geometry::{Point, Rectangle};
use console_core_never::Never;
use console_operating_system::wayland::server::Resource;
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::protocol::{wl_pointer, wl_surface};

#[derive(Clone, Copy)]
pub enum CursorImage<'desktop> {
  Hidden,
  Default(Point<i32>),
  Themed(Rectangle<i32>, &'desktop crate::buffers::Frame),
  Surface(Picture<'desktop>),
}

#[derive(Debug, PartialEq)]
pub(super) enum CursorRevision {
  Hidden,
  Default(Point<i32>),
  Surface(PictureRevision),
}

impl CursorImage<'_> {
  pub(super) fn revision(self) -> Result<CursorRevision, Never> {
    Ok(match self {
      Self::Hidden => CursorRevision::Hidden,
      Self::Default(at) => CursorRevision::Default(at),
      Self::Themed(area, _) => CursorRevision::Default(area.origin),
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
      Self::Hidden | Self::Default(_) => None,
    })
  }
}

impl Desktop {
  pub fn set_pointer_cursor(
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

  pub fn cursor_image_on(&self, display: Display) -> Result<CursorImage<'_>, Never> {
    let Ok(at) = self.cursor_on(display);
    let at_2 = match at {
      Some(position) => position,
      None => return Ok(CursorImage::Hidden),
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
    let Some(arrow) = &self.arrow else {
      return Ok(CursorImage::Default(at));
    };
    let Ok(origin) = super::subtract(at, arrow.hotspot);
    let Ok(width) = console_core_number_conversion::fitted(arrow.frame.size.width);
    let Ok(height) = console_core_number_conversion::fitted(arrow.frame.size.height);
    let area = Rectangle {
      origin,
      size: console_core_geometry::Size { width, height },
    };
    Ok(CursorImage::Themed(area, &arrow.frame))
  }

  pub(super) fn cursor_image(&self, at: Point<i32>) -> Result<CursorImage<'_>, Never> {
    let Ok(constraint) = self.constraints.mode();

    match constraint {
      Some(super::pointer_constraints::Mode::Lock) => return Ok(CursorImage::Hidden),
      Some(super::pointer_constraints::Mode::Confine) | None => {}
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
    let Ok(origin) = super::subtract(at, hotspot);
    let Ok(size) = slot.view.size(frame);
    let Ok(source) = slot.view.view.pixels(slot.view.scale);

    Ok(CursorImage::Surface(Picture {
      area: Rectangle { origin, size },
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
