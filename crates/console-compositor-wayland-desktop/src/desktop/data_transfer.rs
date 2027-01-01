//! Connect the Wayland drag adapter to the desktop's pointer and surface state.

use super::*;
use crate::clipboard::{DragProgress, DragStart};
use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system::wayland::server::DisplayHandle;
use console_operating_system::wayland::server::protocol::{wl_data_device, wl_data_source};

impl Desktop {
  pub fn data_drag_changed(&mut self, progress: DragProgress) -> Result<(), Never> {
    match progress {
      DragProgress::Ended => {
        let Ok(()) = self.request_repaint();
      }
      DragProgress::Continuing => {}
    }

    Ok(())
  }

  pub fn start_data_drag(
    &mut self,
    display: &DisplayHandle,
    device: &wl_data_device::WlDataDevice,
    source: Option<wl_data_source::WlDataSource>,
    origin: wl_surface::WlSurface,
    icon: Option<wl_surface::WlSurface>,
    serial: u32,
  ) -> Result<(), Never> {
    let Ok(dragging) = self.clipboard.dragging();
    let Ok(lock) = self.lock_status();
    let seat = match (self.seat.as_ref(), dragging, lock) {
      (Some(seat), None, LockStatus::Unlocked) => seat,
      (None, _, _) | (_, Some(_), _) | (_, _, LockStatus::Locked) => return Ok(()),
    };
    let Ok(held) = seat.drag_button(&origin, &device.id(), serial);
    let button = match held {
      Some(button) => button,
      None => return Ok(()),
    };
    let icon_id = icon.as_ref().map(Resource::id);

    match self.drag_icon_role(icon_id.as_ref()) {
      Ok(()) => {}
      Err(fault) => {
        device.post_error(fault, "drag icon already has another role");
        return Ok(());
      }
    }

    let start = DragStart {
      display: display.clone(),
      origin,
      icon,
      source,
      button,
    };

    match self.clipboard.start_drag(start) {
      Ok(()) => {}
      Err(fault) => {
        device.post_error(fault, "drag source has already been used");
        return Ok(());
      }
    }

    self.start_data_drag_with_icon_id(icon_id)
  }

  fn start_data_drag_with_icon_id(&mut self, icon_id: Option<ObjectId>) -> Result<(), Never> {
    let icon_surface = match icon_id {
      Some(id) => {
        let Ok(surface) = self.surface_mut(&id);
        surface
      }
      None => None,
    };

    match icon_surface {
      Some(slot) => slot.role = Role::DragIcon(Point::default()),
      None => {}
    }

    let Ok(()) = self.request_repaint();
    self.capture_drag_pointer()
  }

  fn drag_icon_role(&self, icon: Option<&ObjectId>) -> Result<(), wl_data_device::Error> {
    let slot = icon.and_then(|id| {
      let Ok(surface) = self.surface_ref(id);

      surface
    });

    match slot.map(|slot_2| &slot_2.role) {
      None | Some(Role::Unassigned | Role::DragIcon(_)) => Ok(()),
      Some(
        Role::Toplevel
        | Role::Layer
        | Role::Lock
        | Role::Popup
        | Role::Cursor(_)
        | Role::Subsurface(_),
      ) => Err(wl_data_device::Error::Role),
    }
  }

  fn capture_drag_pointer(&mut self) -> Result<(), Never> {
    let position = match self.seat.as_mut() {
      Some(seat) => {
        let Ok(releases) = seat.cancel_pointer_grab();
        self.dismissed_buttons.extend(releases);
        let Ok(position) = seat.position();

        position
      }
      None => return Ok(()),
    };

    self.update_pointer(position, 0, PointerUpdate::Refresh)
  }

  pub(super) fn drag_button(
    &mut self,
    button: u16,
    press: Press,
    time: u32,
  ) -> Result<(), Never> {
    match press {
      Press::Down => {
        let _pressed = self.dismissed_buttons.insert(button);
      }
      Press::Up => {
        let _released = self.dismissed_buttons.remove(&button);
        let Ok(progress) = self.clipboard.release_drag(button);

        match progress {
          DragProgress::Ended => {
            let Ok(()) = self.request_repaint();
            return self.refresh_focus(time);
          }
          DragProgress::Continuing => {}
        }
      }
    }

    Ok(())
  }

  pub(super) fn drag_icon_picture(&self) -> Result<Option<Picture<'_>>, Never> {
    let Ok(icon) = self.clipboard.drag_icon();
    let Ok(pointer) = self.cursor();
    let (surface, cursor) = match (icon, pointer) {
      (Some(surface), Some(cursor)) => (surface, cursor),
      (_, _) => return Ok(None),
    };
    let Ok(slot) = self.surface_ref(&surface.id());
    let mapped = slot.and_then(|slot_2| slot_2.frame.as_ref().map(|frame| (slot_2, frame)));
    let (slot_3, frame) = match mapped {
      Some(mapped_2) => mapped_2,
      None => return Ok(None),
    };
    let offset = match slot_3.role {
      Role::DragIcon(offset) => offset,
      Role::Unassigned
      | Role::Toplevel
      | Role::Popup
      | Role::Layer
      | Role::Lock
      | Role::Cursor(_)
      | Role::Subsurface(_) => return Ok(None),
    };
    let Ok(size) = slot_3.view.size(frame);
    let origin = Point {
      x: cursor.x.within_limits_add(offset.x),
      y: cursor.y.within_limits_add(offset.y),
    };

    Ok(Some(Picture {
      area: Rectangle { origin, size },
      frame,
      transform: slot_3.view.transform,
      source: None,
      border: None,
      surface,
      root: PictureRoot::Surface(surface),
      revision: slot_3.revision,
    }))
  }
}
