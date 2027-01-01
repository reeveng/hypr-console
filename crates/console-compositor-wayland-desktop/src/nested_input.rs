//! Translate the outer Wayland seat into input for the nested output.

use crate::desktop::Desktop;
use console_compositor_core::input::{
  Axis, Input, Press, RelativeMotion, Scroll, Touch, TouchId,
};
use console_compositor_wayland_seat::Modifiers;
use console_compositor_wayland_seat::evdev_key;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Bit;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_operating_system::wayland::client::{
  WEnum,
  protocol::{wl_keyboard, wl_pointer, wl_seat, wl_touch},
};
use console_operating_system::wayland::protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1;
use console_operating_system::wayland::server;
use console_operating_system::wayland::surface::SeatEvent;
use std::fs::File;

pub fn deliver(
  event: SeatEvent,
  host: Size<u32>,
  desktop: &mut Desktop,
  now: u32,
) -> Result<(), Never> {
  match event {
    SeatEvent::Capabilities(has) => {
      let mut available = server::protocol::wl_seat::Capability::empty();

      match Bit::from(has.contains(wl_seat::Capability::Keyboard)) {
        Bit::One => available |= server::protocol::wl_seat::Capability::Keyboard,
        Bit::Zero => {
          let Ok(()) = desktop.input(Input::KeyboardLeft, now);
        }
      }

      match Bit::from(has.contains(wl_seat::Capability::Pointer)) {
        Bit::One => available |= server::protocol::wl_seat::Capability::Pointer,
        Bit::Zero => {
          let Ok(()) = desktop.input(Input::PointerLeft, now);
        }
      }

      match Bit::from(has.contains(wl_seat::Capability::Touch)) {
        Bit::One => available |= server::protocol::wl_seat::Capability::Touch,
        Bit::Zero => {}
      }

      match desktop.seat.as_mut() {
        Some(seat) => {
          let Ok(()) = seat.capabilities(available);
        }
        ::core::option::Option::None => {}
      }
    }
    SeatEvent::Keyboard(event_2) => {
      let Ok(()) = keyboard(event_2, desktop, now);
    }
    SeatEvent::Pointer(event_3) => {
      let Ok(()) = pointer(event_3, host, desktop, now);
    }
    SeatEvent::RelativePointer(motion) => {
      let Ok(()) = relative_pointer(motion, host, desktop, now);
    }
    SeatEvent::PointerCaptureEnded => {
      let Ok(()) = desktop.release_pointer_capture();
    }
    SeatEvent::Touch(event_4) => {
      let Ok(()) = touch(event_4, host, desktop, now);
    }
  }

  Ok(())
}

fn relative_pointer(
  event: zwp_relative_pointer_v1::Event,
  host: Size<u32>,
  desktop: &mut Desktop,
  time: u32,
) -> Result<(), Never> {
  use zwp_relative_pointer_v1::{EVT_RELATIVE_MOTION_OPCODE, Event};

  match (event.opcode(), event) {
    (
      EVT_RELATIVE_MOTION_OPCODE,
      Event::RelativeMotion {
        utime_hi,
        utime_lo,
        dx,
        dy,
        dx_unaccel,
        dy_unaccel,
      },
    ) => {
      let Ok(output) = desktop.primary_display();
      let logical = output.geometry.logical;
      let motion = RelativeMotion {
        microseconds: u64::from(utime_hi).wrapping_shl(u32::BITS) | u64::from(utime_lo),
        delta: Point {
          x: dx * f64::from(logical.width) / f64::from(host.width.max(1)),
          y: dy * f64::from(logical.height) / f64::from(host.height.max(1)),
        },
        unaccelerated: Point {
          x: dx_unaccel,
          y: dy_unaccel,
        },
      };
      desktop.input(Input::RelativeMotion(motion), time)
    }
    (_, _) => Ok(()),
  }
}

fn touch(
  event: wl_touch::Event,
  host: Size<u32>,
  desktop: &mut Desktop,
  now: u32,
) -> Result<(), Never> {
  use wl_touch::{
    EVT_CANCEL_OPCODE, EVT_DOWN_OPCODE, EVT_FRAME_OPCODE, EVT_MOTION_OPCODE, EVT_UP_OPCODE, Event,
  };
  const HOST_DEVICE: u64 = 0;
  let Ok(display) = desktop.primary_display();
  let project = |x, y| Point {
    x: f64::from(display.origin.x)
      + x * f64::from(display.geometry.logical.width) / f64::from(host.width.max(1)),
    y: f64::from(display.origin.y)
      + y * f64::from(display.geometry.logical.height) / f64::from(host.height.max(1)),
  };
  let id = |contact| TouchId {
    device: HOST_DEVICE,
    contact,
  };
  let (touch, time) = match (event.opcode(), event) {
    (
      EVT_DOWN_OPCODE,
      Event::Down {
        id: contact,
        x,
        y,
        time,
        ..
      },
    ) => (
      Touch::Down {
        id: id(contact),
        at: project(x, y),
      },
      time,
    ),
    (
      EVT_MOTION_OPCODE,
      Event::Motion {
        id: contact,
        x,
        y,
        time,
      },
    ) => (
      Touch::Motion {
        id: id(contact),
        at: project(x, y),
      },
      time,
    ),
    (
      EVT_UP_OPCODE,
      Event::Up {
        id: contact, time, ..
      },
    ) => (Touch::Up(id(contact)), time),
    (EVT_FRAME_OPCODE, Event::Frame) => (Touch::Frame, now),
    (EVT_CANCEL_OPCODE, Event::Cancel) => (
      Touch::Cancel {
        device: HOST_DEVICE,
      },
      now,
    ),
    (_, _) => return Ok(()),
  };

  desktop.input(Input::Touch(touch), time)
}

fn keyboard(event: wl_keyboard::Event, desktop: &mut Desktop, now: u32) -> Result<(), Never> {
  use wl_keyboard::{
    EVT_ENTER_OPCODE, EVT_KEY_OPCODE, EVT_KEYMAP_OPCODE, EVT_LEAVE_OPCODE, EVT_MODIFIERS_OPCODE,
    EVT_REPEAT_INFO_OPCODE, Event, KeyState,
  };

  match (event.opcode(), event) {
    (
      EVT_KEYMAP_OPCODE,
      Event::Keymap {
        fd,
        size,
        format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
      },
    ) => match desktop.seat.as_mut() {
      Some(seat) => {
        match seat.host_keymap(File::from(fd), size) {
          Err(fault) => {
            console_core_logging::warn!("nested keymap: {fault}");
          }
          ::core::result::Result::Ok(_) => {}
        };
      }
      ::core::option::Option::None => {}
    },
    (EVT_REPEAT_INFO_OPCODE, Event::RepeatInfo { rate, delay }) => match desktop.seat.as_mut() {
      Some(seat) => {
        let Ok(()) = seat
          .host_repeat(console_operating_system::wayland::key_repeat::RepeatInfo { rate, delay });
      }
      ::core::option::Option::None => {}
    },
    (EVT_ENTER_OPCODE, Event::Enter { keys, .. }) => {
      let Ok(()) = keyboard_for_enter(desktop, now, &keys);
    }
    (EVT_LEAVE_OPCODE, Event::Leave { .. }) => {
      let Ok(()) = desktop.input(Input::KeyboardLeft, now);
    }
    (
      EVT_KEY_OPCODE,
      Event::Key {
        key,
        time,
        state: WEnum::Value(KeyState::Pressed),
        ..
      },
    ) => {
      let Ok(()) = deliver_edge(
        desktop,
        EdgeDevice::Keyboard,
        WireEdge {
          code: key,
          time,
          press: Press::Down,
        },
      );
    }
    (
      EVT_KEY_OPCODE,
      Event::Key {
        key,
        time,
        state: WEnum::Value(KeyState::Released),
        ..
      },
    ) => {
      let Ok(()) = deliver_edge(
        desktop,
        EdgeDevice::Keyboard,
        WireEdge {
          code: key,
          time,
          press: Press::Up,
        },
      );
    }
    (
      EVT_MODIFIERS_OPCODE,
      Event::Modifiers {
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
        ..
      },
    ) => {
      let Ok(serial) = desktop.next_serial();

      match desktop.seat.as_mut() {
        Some(seat) => {
          let Ok(()) = seat.host_modifiers(
            Modifiers {
              depressed: mods_depressed,
              latched: mods_latched,
              locked: mods_locked,
              group,
            },
            serial,
          );
        }
        ::core::option::Option::None => {}
      }
    }
    (_, _) => {}
  }

  Ok(())
}

fn keyboard_for_enter(
  desktop: &mut Desktop,
  now: u32,
  keys: &std::vec::Vec<u8>,
) -> Result<(), Never> {
  match desktop.seat.as_mut() {
    Some(seat) => {
      let Ok(()) = seat.host_pressed_keys(keys);
    }
    ::core::option::Option::None => {}
  }

  desktop.input(Input::KeyboardEntered, now)
}

fn pointer(
  event: wl_pointer::Event,
  host: Size<u32>,
  desktop: &mut Desktop,
  now: u32,
) -> Result<(), Never> {
  use wl_pointer::{
    ButtonState, EVT_AXIS_OPCODE, EVT_BUTTON_OPCODE, EVT_ENTER_OPCODE, EVT_LEAVE_OPCODE,
    EVT_MOTION_OPCODE, Event,
  };

  match (event.opcode(), event) {
    (
      EVT_ENTER_OPCODE,
      Event::Enter {
        surface_x,
        surface_y,
        ..
      },
    ) => {
      let Ok(()) = move_pointer(
        desktop,
        host,
        Point {
          x: surface_x,
          y: surface_y,
        },
        now,
      );
    }
    (
      EVT_MOTION_OPCODE,
      Event::Motion {
        surface_x,
        surface_y,
        time,
      },
    ) => {
      let Ok(()) = move_pointer(
        desktop,
        host,
        Point {
          x: surface_x,
          y: surface_y,
        },
        time,
      );
    }
    (EVT_LEAVE_OPCODE, Event::Leave { .. }) => {
      let Ok(()) = desktop.input(Input::PointerLeft, now);
    }
    (
      EVT_BUTTON_OPCODE,
      Event::Button {
        button,
        time,
        state: WEnum::Value(ButtonState::Pressed),
        ..
      },
    ) => {
      let Ok(()) = deliver_edge(
        desktop,
        EdgeDevice::Pointer,
        WireEdge {
          code: button,
          time,
          press: Press::Down,
        },
      );
    }
    (
      EVT_BUTTON_OPCODE,
      Event::Button {
        button,
        time,
        state: WEnum::Value(ButtonState::Released),
        ..
      },
    ) => {
      let Ok(()) = deliver_edge(
        desktop,
        EdgeDevice::Pointer,
        WireEdge {
          code: button,
          time,
          press: Press::Up,
        },
      );
    }
    (
      EVT_AXIS_OPCODE,
      Event::Axis {
        time,
        axis: WEnum::Value(wl_pointer::Axis::HorizontalScroll),
        value,
      },
    ) => {
      let Ok(()) = desktop.input(
        Input::Scroll(Scroll::Distance {
          axis: Axis::Horizontal,
          distance: value,
        }),
        time,
      );
    }
    (
      EVT_AXIS_OPCODE,
      Event::Axis {
        time,
        axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
        value,
      },
    ) => {
      let Ok(()) = desktop.input(
        Input::Scroll(Scroll::Distance {
          axis: Axis::Vertical,
          distance: value,
        }),
        time,
      );
    }
    (_, _) => {}
  }

  Ok(())
}

struct WireEdge {
  code: u32,
  time: u32,
  press: Press,
}

enum EdgeDevice {
  Keyboard,
  Pointer,
}

fn deliver_edge(desktop: &mut Desktop, device: EdgeDevice, edge: WireEdge) -> Result<(), Never> {
  let code = match u16::try_from(edge.code) {
    Ok(code) => code,
    Err(_outside_evdev_range) => return Ok(()),
  };
  let Ok(input) = match device {
    EdgeDevice::Keyboard => evdev_key(code, edge.press),
    EdgeDevice::Pointer => Ok(Input::Button {
      code,
      press: edge.press,
    }),
  };

  desktop.input(input, edge.time)
}

fn move_pointer(
  desktop: &mut Desktop,
  host: Size<u32>,
  position: Point<f64>,
  time: u32,
) -> Result<(), Never> {
  let Ok(output) = desktop.primary_display();
  let Ok(local) = project_position(position, host, output.geometry.logical);
  let absolute = Point {
    x: output.origin.x.within_limits_add(local.x),
    y: output.origin.y.within_limits_add(local.y),
  };

  desktop.input(Input::PointerAt(absolute), time)
}

pub fn project_position(
  position: Point<f64>,
  from: Size<u32>,
  to: Size<u32>,
) -> Result<Point<i32>, Never> {
  let Ok(x) =
    toward_zero_i32((position.x * f64::from(to.width) / f64::from(from.width.max(1))).floor());
  let Ok(y) =
    toward_zero_i32((position.y * f64::from(to.height) / f64::from(from.height.max(1))).floor());

  Ok(Point { x, y })
}
