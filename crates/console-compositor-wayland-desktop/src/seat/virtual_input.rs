//! Route virtual devices to the unlocked seat. Keep the hardware keymap and
//! modifiers independent of the on-screen keyboard's current alphabet.

use super::*;
use crate::desktop::{output::OutputBinding, session_lock::LockStatus};
use crate::protocol::{HandleRequest, RequestContext};
use console_compositor_core::input::{Axis, Input, Press, Scroll};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_operating_system::wayland::protocols_misc::zwp_virtual_keyboard_v1::server::{
  zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
  zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::server::{
  zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
  zwlr_virtual_pointer_v1::{self, ZwlrVirtualPointerV1},
};
use console_operating_system::wayland::server::WEnum;

pub(super) fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _keys = display.create_global::<Desktop, ZwpVirtualKeyboardManagerV1, ()>(1, ());
  let _pointer = display.create_global::<Desktop, ZwlrVirtualPointerManagerV1, ()>(2, ());
  Ok(())
}

impl crate::protocol::SimpleGlobal for ZwpVirtualKeyboardManagerV1 {}

impl HandleRequest<ZwpVirtualKeyboardManagerV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    manager: &ZwpVirtualKeyboardManagerV1,
    request: zwp_virtual_keyboard_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    let opcode = request.opcode();

    match request {
      zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. } => {
        let _wire = data.init(id, ());
      }
      _ => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ZwpVirtualKeyboardV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwpVirtualKeyboardV1,
    request: zwp_virtual_keyboard_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_virtual_keyboard_v1::Request;
    let Ok(serial) = state.next_serial();
    let Ok(lock) = state.lock_status();
    let seat = match state.seat.as_mut() {
      Some(seat) => seat,
      None => return Ok(()),
    };

    match (lock, &request) {
      (LockStatus::Locked, Request::Key { .. }) => Ok(()),
      _ => seat.virtual_keyboard(wire, request, serial),
    }
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwpVirtualKeyboardV1,
    _: &(),
  ) -> Result<(), Never> {
    match state.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.remove_virtual_keyboard(wire);
      }
      None => {}
    }

    Ok(())
  }
}

impl crate::protocol::SimpleGlobal for ZwlrVirtualPointerManagerV1 {}

struct Pointer(Option<OutputBinding>);

impl HandleRequest<ZwlrVirtualPointerManagerV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    manager: &ZwlrVirtualPointerManagerV1,
    request: zwlr_virtual_pointer_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwlr_virtual_pointer_manager_v1::{
      REQ_CREATE_VIRTUAL_POINTER_SINCE, REQ_CREATE_VIRTUAL_POINTER_WITH_OUTPUT_SINCE,
      REQ_DESTROY_SINCE, Request,
    };
    let opcode = request.opcode();
    let (id, binding) = match (manager.version(), request) {
      (REQ_CREATE_VIRTUAL_POINTER_SINCE.., Request::CreateVirtualPointer { id, .. }) => {
        (id, None)
      }
      (
        REQ_CREATE_VIRTUAL_POINTER_WITH_OUTPUT_SINCE..,
        Request::CreateVirtualPointerWithOutput { id, output, .. },
      ) => {
        let target = output.and_then(|wire| wire.data::<OutputBinding>().copied());
        (id, target)
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
        return Ok(());
      }
    };
    let _wire = data.init(id, Pointer(binding));

    Self::request_seat(state)
  }
}

impl Desktop {
  fn request_seat(state: &mut Self) -> Result<(), Never> {
    match state.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat.add_virtual_pointer();
      }
      None => {}
    }

    Ok(())
  }
}

fn position((value, extent): (u32, u32), length: u32) -> Result<i32, Never> {
  let scaled = u64::from(value)
    .within_limits_multiply(u64::from(length))
    .div_euclid(u64::from(extent.max(1)));
  console_core_number_conversion::fitted(scaled.min(u64::from(length.within_limits_subtract(1))))
}

impl HandleRequest<ZwlrVirtualPointerV1, Pointer> for Desktop {
  fn request(
    state: &mut Self,
    _: &ZwlrVirtualPointerV1,
    request: zwlr_virtual_pointer_v1::Request,
    pointer: &Pointer,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwlr_virtual_pointer_v1::Request;

    match state.lock_status() {
      Ok(LockStatus::Unlocked) => {}
      Ok(LockStatus::Locked) => return Ok(()),
    }

    let (input, time) = match request {
      Request::Motion { time, dx, dy } => {
        let Ok(x) = console_core_number_conversion::whole_i32(dx);
        let Ok(y) = console_core_number_conversion::whole_i32(dy);
        (Input::PointerBy(Point { x, y }), time)
      }
      Request::MotionAbsolute {
        time,
        x,
        y,
        x_extent: x_extent @ 1..,
        y_extent: y_extent @ 1..,
      } => {
        let display = match pointer.0 {
          Some(binding) => match state.bound_display(binding) {
            Ok(Some(display)) => display,
            Ok(None) => return Ok(()),
          },
          None => {
            let Ok(display) = state.selected_display();
            display
          }
        };
        let Ok(dx) = position((x, x_extent), display.geometry.logical.width);
        let Ok(dy) = position((y, y_extent), display.geometry.logical.height);
        (
          Input::PointerAt(Point {
            x: display.origin.x.within_limits_add(dx),
            y: display.origin.y.within_limits_add(dy),
          }),
          time,
        )
      }
      Request::Button {
        time,
        button,
        state: WEnum::Value(edge),
      } => {
        let code = match u16::try_from(button) {
          Ok(code) => code,
          Err(_invalid_button) => return Ok(()),
        };
        (
          Input::Button {
            code,
            press: Press::from(edge == wl_pointer::ButtonState::Pressed),
          },
          time,
        )
      }
      Request::Axis {
        time,
        axis: WEnum::Value(axis),
        value,
      }
      | Request::AxisDiscrete {
        time,
        axis: WEnum::Value(axis),
        value,
        ..
      } => {
        let direction = match axis {
          wl_pointer::Axis::VerticalScroll => Axis::Vertical,
          wl_pointer::Axis::HorizontalScroll => Axis::Horizontal,
          _ => return Ok(()),
        };
        (
          Input::Scroll(Scroll::Distance {
            axis: direction,
            distance: value,
          }),
          time,
        )
      }
      _ => return Ok(()),
    };
    let Ok(()) = state.input(input, time);

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    _: &ZwlrVirtualPointerV1,
    _: &Pointer,
  ) -> Result<(), Never> {
    let seat = match state.seat.as_mut() {
      Some(seat) => seat,
      None => return Ok(()),
    };
    let Ok(available) = seat.remove_virtual_pointer();

    match available {
      Bit::Zero => {
        let Ok(()) = state.input(Input::PointerLeft, 0);
      }
      Bit::One => {}
    }

    Ok(())
  }
}
