//! Forward relative motion to pointers on the focused seat and client.

use super::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_core_never::Never;
use console_operating_system::wayland::protocols::wp::relative_pointer::zv1::server::{
  zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::{DisplayHandle, Resource};

use zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1;
use zwp_relative_pointer_v1::ZwpRelativePointerV1;

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, ZwpRelativePointerManagerV1, ()>(1, ());

  Ok(())
}

impl crate::protocol::SimpleGlobal for ZwpRelativePointerManagerV1 {}

impl HandleRequest<ZwpRelativePointerManagerV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    manager: &ZwpRelativePointerManagerV1,
    request: zwp_relative_pointer_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_relative_pointer_manager_v1::{
      REQ_DESTROY_SINCE, REQ_GET_RELATIVE_POINTER_SINCE, Request,
    };
    let opcode = request.opcode();

    match (manager.version(), request) {
      (REQ_GET_RELATIVE_POINTER_SINCE.., Request::GetRelativePointer { id, pointer }) => {
        let wire = data.init(id, ());

        match state.seat.as_mut() {
          Some(seat) => {
            let Ok(()) = seat.add_relative_pointer(pointer, wire);
          }
          None => {}
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ZwpRelativePointerV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &ZwpRelativePointerV1,
    _: zwp_relative_pointer_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ZwpRelativePointerV1,
    _: &(),
  ) -> Result<(), Never> {
    match desktop.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.remove_relative_pointer(wire);
      }
      None => {}
    }

    Ok(())
  }
}
