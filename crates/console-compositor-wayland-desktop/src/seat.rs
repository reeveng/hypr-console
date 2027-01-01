//! Bind seat devices and apply desktop policy before delivering input.
use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_wayland_seat::Seat;
use console_core_computer_concepts::Bit;
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::protocol::{wl_keyboard, wl_pointer, wl_seat};
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};

pub mod relative;
mod touch;
mod virtual_input;

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(()) = virtual_input::register(display);
    let _seat = display.create_global::<Desktop, wl_seat::WlSeat, ()>(5, ());
  };

  Ok(())
}

impl GlobalDispatch<wl_seat::WlSeat, ()> for Desktop {
  fn bind(
    state: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<wl_seat::WlSeat>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let bound = data.init(resource, ());
    let Ok(()) = Seat::bind(state.seat.as_mut(), bound);
  }
}

enum SeatDevice {
  Keyboard(New<wl_keyboard::WlKeyboard>),
  Pointer(New<wl_pointer::WlPointer>),
  Touch(New<console_operating_system::wayland::server::protocol::wl_touch::WlTouch>),
}

impl HandleRequest<wl_seat::WlSeat, ()> for Desktop {
  fn request(
    state: &mut Self,
    resource: &wl_seat::WlSeat,
    request: wl_seat::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_seat::{
      REQ_GET_KEYBOARD_SINCE, REQ_GET_POINTER_SINCE, REQ_GET_TOUCH_SINCE, REQ_RELEASE_SINCE,
      Request,
    };
    let opcode = request.opcode();
    let (device, capability, name) = match (resource.version(), request) {
      (REQ_GET_KEYBOARD_SINCE.., Request::GetKeyboard { id }) => (
        SeatDevice::Keyboard(id),
        wl_seat::Capability::Keyboard,
        "keyboard",
      ),
      (REQ_GET_POINTER_SINCE.., Request::GetPointer { id }) => (
        SeatDevice::Pointer(id),
        wl_seat::Capability::Pointer,
        "pointer",
      ),
      (REQ_GET_TOUCH_SINCE.., Request::GetTouch { id }) => {
        (SeatDevice::Touch(id), wl_seat::Capability::Touch, "touch")
      }
      (REQ_RELEASE_SINCE.., Request::Release) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(resource, opcode);
        return Ok(());
      }
    };
    let Ok(serial) = state.next_serial();
    let seat = match state
      .seat
      .as_mut()
      .reject(|seat| matches!(seat.has_seen(capability), Ok(Bit::Zero)))
    {
      Some(seat) => seat,
      None => {
        resource.post_error(
          wl_seat::Error::MissingCapability,
          format!("{name} is unavailable"),
        );

        return Ok(());
      }
    };

    match device {
      SeatDevice::Keyboard(id) => {
        let Ok(()) = seat.add_keyboard(data.init(id, ()), serial);
      }
      SeatDevice::Pointer(id) => {
        let Ok(()) = seat.add_pointer(data.init(id, ()));
      }
      SeatDevice::Touch(id) => {
        let Ok(()) = seat.add_touch(data.init(id, ()));
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    resource: &wl_seat::WlSeat,
    _: &(),
  ) -> Result<(), Never> {
    match &mut state.seat {
      Some(seat) => {
        let Ok(()) = seat.remove_resource(resource);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

impl HandleRequest<wl_keyboard::WlKeyboard, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &wl_keyboard::WlKeyboard,
    _: wl_keyboard::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    keyboard: &wl_keyboard::WlKeyboard,
    _: &(),
  ) -> Result<(), Never> {
    match &mut state.seat {
      Some(seat) => {
        let Ok(()) = seat.remove_keyboard(keyboard);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}

impl HandleRequest<wl_pointer::WlPointer, ()> for Desktop {
  fn request(
    state: &mut Self,
    pointer: &wl_pointer::WlPointer,
    request: wl_pointer::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wl_pointer::{REQ_RELEASE_SINCE, REQ_SET_CURSOR_SINCE, Request};
    let opcode = request.opcode();

    match (pointer.version(), request) {
      (
        REQ_SET_CURSOR_SINCE..,
        Request::SetCursor {
          serial,
          surface,
          hotspot_x,
          hotspot_y,
        },
      ) => {
        let changed = state.set_pointer_cursor(
          pointer,
          serial,
          surface.as_ref(),
          Point {
            x: hotspot_x,
            y: hotspot_y,
          },
        );

        match changed {
          Ok(()) => {}
          Err(fault) => pointer.post_error(
            wl_pointer::Error::Role,
            format!("invalid cursor surface: {fault:?}"),
          ),
        }
      }
      (REQ_RELEASE_SINCE.., Request::Release) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(pointer, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    pointer: &wl_pointer::WlPointer,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.remove_pointer_constraints(pointer);

    match &mut state.seat {
      Some(seat) => {
        let Ok(()) = seat.remove_pointer(pointer);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }
}
