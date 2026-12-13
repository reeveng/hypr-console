//! Forward relative motion to pointers on the focused seat and client.

use super::{Desktop, Seat, wl_pointer, wl_seat};
use crate::protocol::unsupported_request;
use console_compositor_core::input::RelativeMotion;
use console_core_computer_concepts::Bit;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_wayland::protocols::wp::relative_pointer::zv1::server::{
  zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use console_wayland::server::backend::ClientId;
use console_wayland::server::{
  Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1;
use zwp_relative_pointer_v1::ZwpRelativePointerV1;

pub(super) struct RelativePointer {
  parent: wl_pointer::WlPointer,
  wire: ZwpRelativePointerV1,
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, ZwpRelativePointerManagerV1, ()>(1, ());

  Ok(())
}

impl Seat {
  pub(super) fn release_relative_pointers(
    &mut self,
    parent: &wl_pointer::WlPointer,
  ) -> Result<(), Never> {
    self
      .relative_pointers
      .retain(|pointer| pointer.parent != *parent);

    Ok(())
  }

  pub fn relative_motion(&self, motion: RelativeMotion) -> Result<(), Never> {
    let Ok(target) = self.pointer_focus.target();
    let available = Bit::from(self.available.contains(wl_seat::Capability::Pointer));
    let living_target = target.filter(|entry| entry.surface.is_alive());
    let focused = match (available, living_target) {
      (Bit::One, Some(focused_target)) => focused_target.surface.id(),
      (Bit::One, None) | (Bit::Zero, _) => return Ok(()),
    };
    let Ok(high) = fitted::<u64, u32>(motion.microseconds.wrapping_shr(u32::BITS));
    let Ok(low) = fitted::<u64, u32>(motion.microseconds & u64::from(u32::MAX));

    for pointer in self.relative_pointers.iter().filter(|pointer| {
      pointer.wire.is_alive()
        && pointer.parent.is_alive()
        && pointer.wire.id().same_client_as(&focused)
    }) {
      pointer.wire.relative_motion(
        high,
        low,
        motion.delta.x,
        motion.delta.y,
        motion.unaccelerated.x,
        motion.unaccelerated.y,
      );
    }

    Ok(())
  }
}

impl GlobalDispatch<ZwpRelativePointerManagerV1, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    manager: New<ZwpRelativePointerManagerV1>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _bound = data.init(manager, ());
  }
}

impl Dispatch<ZwpRelativePointerManagerV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    _: &Client,
    manager: &ZwpRelativePointerManagerV1,
    request: zwp_relative_pointer_manager_v1::Request,
    _: &(),
    _: &DisplayHandle,
    data: &mut DataInit<'_, Self>,
  ) {
    use zwp_relative_pointer_manager_v1::{
      REQ_DESTROY_SINCE, REQ_GET_RELATIVE_POINTER_SINCE, Request,
    };
    let opcode = request.opcode();

    match (manager.version(), request) {
      (REQ_GET_RELATIVE_POINTER_SINCE.., Request::GetRelativePointer { id, pointer }) => {
        let wire = data.init(id, ());

        match state
          .seat
          .as_mut()
          .filter(|seat| seat.pointers.contains(&pointer))
        {
          Some(seat) => seat.relative_pointers.push(RelativePointer {
            parent: pointer,
            wire,
          }),
          None => {}
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }
  }
}

impl Dispatch<ZwpRelativePointerV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &Client,
    _: &ZwpRelativePointerV1,
    _: zwp_relative_pointer_v1::Request,
    _: &(),
    _: &DisplayHandle,
    _: &mut DataInit<'_, Self>,
  ) {
  }

  fn destroyed(desktop: &mut Self, _: ClientId, wire: &ZwpRelativePointerV1, _: &()) {
    match desktop.seat.as_mut() {
      Some(seat) => seat
        .relative_pointers
        .retain(|pointer| pointer.wire != *wire),
      None => {}
    }
  }
}
