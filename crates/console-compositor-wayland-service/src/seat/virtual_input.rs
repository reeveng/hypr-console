//! Route virtual devices to the unlocked seat. Keep the hardware keymap and
//! modifiers independent of the on-screen keyboard's current alphabet.

use super::*;
use crate::desktop::{output::OutputBinding, session_lock::LockStatus};
use crate::protocol::{HandleRequest, RequestContext};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_operating_system::shared_memory::LocalMemory;
use console_operating_system::wayland::protocols_misc::zwp_virtual_keyboard_v1::server::{
  zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
  zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::server::{
  zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
  zwlr_virtual_pointer_v1::{self, ZwlrVirtualPointerV1},
};
use console_operating_system::wayland::server::WEnum;
use input::Input;

pub(super) fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _keys = display.create_global::<Desktop, ZwpVirtualKeyboardManagerV1, ()>(1, ());
  let _pointer = display.create_global::<Desktop, ZwlrVirtualPointerManagerV1, ()>(2, ());
  Ok(())
}

pub(super) struct Keyboard {
  map: Keymap,
  modifiers: Modifiers,
}

fn keymap(file: File, size: u32) -> io::Result<Keymap> {
  let mut bytes = keymap_run_shared(&file, size)?;
  run_shared(filesystem::read_exact_at(0, &mut bytes), &file)?;

  match bytes.last() {
    Some(0) => {}
    Some(_) | None => return Err(io::Error::other("unterminated virtual keyboard keymap")),
  }

  let chunks = [bytes.as_slice()];
  let memory = sealed_bytes("console-virtual-keymap", &chunks).run(&mut LocalMemory)?;
  Ok(Keymap {
    file: memory.file,
    size,
  })
}

fn keymap_run_shared(file: &File, size: u32) -> io::Result<std::vec::Vec<u8>> {
  let is_file_equality = keymap_run_shared_is_file_equality(file, size)?;

  match is_file_equality {
    Equality::Equal => {}
    Equality::Unequal => return Err(io::Error::other("invalid virtual keyboard keymap extent")),
  }

  let Ok(count) = console_core_number_conversion::index(u64::from(size));
  let bytes = vec![0; count.min(4_194_304)];
  Ok(bytes)
}

fn keymap_run_shared_is_file_equality(file: &File, size: u32) -> io::Result<Equality> {
  let metadata = run_shared(filesystem::file_metadata(), file)?;

  Ok(match Equality::from(metadata.is_file()) {
    Equality::Equal => match Equality::from((1..=4_194_304).contains(&size)) {
      Equality::Equal => Equality::from(metadata.len() >= u64::from(size)),
      Equality::Unequal => Equality::Unequal,
    },
    Equality::Unequal => Equality::Unequal,
  })
}

impl crate::protocol::SimpleGlobal for ZwpVirtualKeyboardManagerV1 {}

impl HandleRequest<ZwpVirtualKeyboardManagerV1, ()> for Desktop {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "The generated protocol enum is non-exhaustive and unknown requests need a fallback"
    )
  )]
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
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "The generated protocol enum is non-exhaustive and unknown requests need a fallback"
    )
  )]
  fn request(
    state: &mut Self,
    wire: &ZwpVirtualKeyboardV1,
    request: zwp_virtual_keyboard_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_virtual_keyboard_v1::{Error, Request};
    let Ok(serial) = state.next_serial();
    let Ok(lock) = state.lock_status();
    let seat = match state.seat.as_mut() {
      Some(seat) => seat,
      None => return Ok(()),
    };

    match request {
      Request::Keymap {
        format: 1,
        fd,
        size,
      } => match keymap(File::from(fd), size) {
        Ok(map) => {
          let _old = seat.virtual_keys.insert(
            wire.id(),
            Keyboard {
              map,
              modifiers: Modifiers::default(),
            },
          );
        }
        Err(why) => wire.post_error(Error::NoKeymap, why.to_string()),
      },
      Request::Modifiers {
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
      } => match seat.virtual_keys.get_mut(&wire.id()) {
        Some(keyboard) => {
          keyboard.modifiers = Modifiers {
            depressed: mods_depressed,
            latched: mods_latched,
            locked: mods_locked,
            group,
          }
        }
        None => wire.post_error(Error::NoKeymap, "no keyboard layout"),
      },
      Request::Key {
        time,
        key,
        state: edge,
      } => {
        let keyboard = match (lock, seat.virtual_keys.get(&wire.id())) {
          (LockStatus::Unlocked, Some(keyboard)) => keyboard,
          (LockStatus::Locked, _) => return Ok(()),
          (_, None) => {
            wire.post_error(Error::NoKeymap, "no keyboard layout");
            return Ok(());
          }
        };
        let direction = match edge {
          0 => wl_keyboard::KeyState::Released,
          1 => wl_keyboard::KeyState::Pressed,
          _ => return Ok(()),
        };
        let Ok(()) = seat.virtual_key(keyboard, key, direction, EventStamp { time, serial });
      }
      Request::Destroy => {}
      _ => wire.post_error(Error::NoKeymap, "unsupported keyboard request"),
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwpVirtualKeyboardV1,
    _: &(),
  ) -> Result<(), Never> {
    match state.seat.as_mut() {
      Some(seat) => {
        let _removed = seat.virtual_keys.remove(&wire.id());
      }
      None => {}
    }

    Ok(())
  }
}

impl Seat {
  pub(crate) fn paste(
    &self,
    target: &wl_surface::WlSurface,
    [down, up]: [u32; 2],
  ) -> Result<(), ()> {
    (self.keyboard_focus.as_ref() == Some(target))
      .then_some(())
      .ok_or(())?;
    let Ok(clients) = client_resources(&self.keyboards, target);
    let mut delivered = None;

    for client in clients {
      client.modifiers(down, 4, 0, 0, 0);
      client.key(down, 0, 47, wl_keyboard::KeyState::Pressed);
      client.key(up, 0, 47, wl_keyboard::KeyState::Released);
      let Ok(()) = self.send_modifiers(client, up);
      delivered = Some(());
    }

    delivered.ok_or(())
  }

  fn virtual_key(
    &self,
    keyboard: &Keyboard,
    key: u32,
    direction: wl_keyboard::KeyState,
    EventStamp { time, serial }: EventStamp,
  ) -> Result<(), Never> {
    let (surface, hardware) = match (&self.keyboard_focus, &self.keymap) {
      (Some(surface), Some(map)) => (surface, map),
      _ => return Ok(()),
    };
    let Ok(clients) = client_resources(&self.keyboards, surface);
    let modifiers = keyboard.modifiers;

    for client in clients {
      client.keymap(
        wl_keyboard::KeymapFormat::XkbV1,
        keyboard.map.file.as_fd(),
        keyboard.map.size,
      );
      client.modifiers(
        serial,
        modifiers.depressed,
        modifiers.latched,
        modifiers.locked,
        modifiers.group,
      );
      client.key(serial, time, key, direction);
      client.keymap(
        wl_keyboard::KeymapFormat::XkbV1,
        hardware.file.as_fd(),
        hardware.size,
      );
      let Ok(()) = self.send_modifiers(client, serial);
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
        seat.virtual_pointers = seat.virtual_pointers.within_limits_add(1);
        let Ok(()) = seat.capabilities(seat.device_capabilities);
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
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "The generated protocol enum is non-exhaustive and unknown requests need a fallback"
    )
  )]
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
    seat.virtual_pointers = seat.virtual_pointers.within_limits_subtract(1);
    let Ok(()) = seat.capabilities(seat.device_capabilities);

    match Bit::from(seat.available.contains(wl_seat::Capability::Pointer)) {
      Bit::Zero => {
        let Ok(()) = state.input(Input::PointerLeft, 0);
      }
      Bit::One => {}
    }

    Ok(())
  }
}
