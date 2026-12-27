//! The layer above the devices: one event, in one vocabulary.  What a program
//! wants to know is which button a person pressed. DeviceKind device file said so is
//! an accident of how the controller was published this boot, and every program
//! that has had to know it has been wrong about it at least once -- the paddles
//! arrive as function keys, X arrives as a function key, and everything else
//! arrives as itself, so a reader that knew only the pad silently missed a
//! third of the front of the machine.  So a press is `South` here, and a
//! program that wants to say what A does never learns that A is `BTN_SOUTH` on
//! one node and might not be on the next. `console_input_gamepad::routing` is
//! the table that says which is which and `console_input_gamepad::vocabulary`
//! turns a profile's word into a person's; both are shared with the daemon
//! rather than written twice.  Nothing here opens anything or holds any state.
//! The same event named twice is named the same way, which is what makes a
//! transcript of someone pressing buttons a test.

use console_core_never::Never;
use console_input_event_devices::EventType;
use console_input_gamepad::routing::{self, Hat};
use console_input_gamepad::vocabulary::{trigger_of_axis, trigger_of_button};

use crate::devices::DeviceKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
  Down,
  Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
  Pressed {
    button: &'static str,
    direction: Direction,
  },
  Trigger {
    trigger: &'static str,
    direction: Direction,
  },
  Pulled {
    trigger: &'static str,
    value: i32,
  },
  Typed {
    code: u16,
    direction: Direction,
  },
  Unnamed {
    code: u16,
    direction: Direction,
  },
  None,
}

fn from_typing(kind: EventType, code: u16, value: i32) -> Result<InputEvent, Never> {
  match kind {
    EventType::KEY => key_event(code, value),
    _ => Ok(InputEvent::None),
  }
}

fn from_axis(code: u16, value: i32) -> Result<InputEvent, Never> {
  let Ok(pulled) = trigger_of_axis(code);

  match pulled {
    Some(trigger) => Ok(InputEvent::Pulled { trigger, value }),
    None => hat(code, value),
  }
}

fn from_controller(
  which: DeviceKind,
  kind: EventType,
  code: u16,
  value: i32,
) -> Result<InputEvent, Never> {
  match kind {
    EventType::KEY => key(which, code, value),
    EventType::ABSOLUTE => from_axis(code, value),
    _ => Ok(InputEvent::None),
  }
}

pub fn translate(
  which: DeviceKind,
  kind: EventType,
  code: u16,
  value: i32,
) -> Result<InputEvent, Never> {
  match which {
    DeviceKind::Touch => Ok(InputEvent::None),
    DeviceKind::Typing => from_typing(kind, code, value),
    DeviceKind::Pad | DeviceKind::Keys => from_controller(which, kind, code, value),
  }
}

fn key_event(code: u16, value: i32) -> Result<InputEvent, Never> {
  Ok(match value {
    1 => InputEvent::Typed {
      code,
      direction: Direction::Down,
    },
    0 => InputEvent::Typed {
      code,
      direction: Direction::Up,
    },
    _ => InputEvent::None,
  })
}

fn direction_of(value: i32) -> Result<Option<Direction>, Never> {
  Ok(match value {
    1 => Some(Direction::Down),
    0 => Some(Direction::Up),
    _ => None,
  })
}

fn named_button(which: DeviceKind, code: u16) -> Result<Option<&'static str>, Never> {
  match which {
    DeviceKind::Pad => routing::button_of_pad(code),
    DeviceKind::Keys => routing::button_of_key(code),
    DeviceKind::Typing | DeviceKind::Touch => Ok(None),
  }
}

fn key(which: DeviceKind, code: u16, value: i32) -> Result<InputEvent, Never> {
  let Ok(heard) = direction_of(value);

  let direction = match heard {
    Some(direction) => direction,
    None => return Ok(InputEvent::None),
  };

  let Ok(named) = named_button(which, code);

  match named {
    Some(button) => Ok(InputEvent::Pressed { button, direction }),
    None => trigger(code, direction),
  }
}

fn trigger(code: u16, direction: Direction) -> Result<InputEvent, Never> {
  let Ok(pulled) = trigger_of_button(code);

  Ok(match pulled {
    Some(trigger) => InputEvent::Trigger { trigger, direction },
    None => InputEvent::Unnamed { code, direction },
  })
}

fn hat(code: u16, value: i32) -> Result<InputEvent, Never> {
  let Ok(axis) = routing::is_hat(code);

  Ok(match axis {
    Hat::NotAnAxis => InputEvent::None,
    Hat::Axis => {
      let Ok(named) = routing::button_of_hat(code, value);

      match named {
        Some(button) => InputEvent::Pressed {
          button,
          direction: Direction::Down,
        },
        None => InputEvent::None,
      }
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_input_event_devices::{AbsoluteAxisCode, KeyCode};

  #[test]
  fn a_face_button_is_named_off_the_pad() {
    assert_eq!(
      translate(DeviceKind::Pad, EventType::KEY, KeyCode::BTN_SOUTH.0, 1),
      Ok(InputEvent::Pressed {
        button: "South",
        direction: Direction::Down
      })
    );
    assert_eq!(
      translate(DeviceKind::Pad, EventType::KEY, KeyCode::BTN_SOUTH.0, 0),
      Ok(InputEvent::Pressed {
        button: "South",
        direction: Direction::Up
      })
    );
  }

  #[test]
  fn the_same_code_off_the_other_device_is_a_different_button() {
    assert_eq!(
      translate(DeviceKind::Keys, EventType::KEY, KeyCode::BTN_SOUTH.0, 1),
      Ok(InputEvent::Unnamed {
        code: KeyCode::BTN_SOUTH.0,
        direction: Direction::Down
      })
    );
    assert_eq!(
      translate(DeviceKind::Keys, EventType::KEY, KeyCode::KEY_F22.0, 1),
      Ok(InputEvent::Pressed {
        button: "North",
        direction: Direction::Down
      }),
      "X arrives as a key, and the keyboard is the device it arrives on"
    );
    assert_eq!(
      translate(DeviceKind::Pad, EventType::KEY, KeyCode::KEY_F22.0, 1),
      Ok(InputEvent::Unnamed {
        code: KeyCode::KEY_F22.0,
        direction: Direction::Down
      })
    );
  }

  #[test]
  fn a_key_held_down_is_not_pressed_again() {
    assert_eq!(
      translate(DeviceKind::Keys, EventType::KEY, KeyCode::KEY_F13.0, 2),
      Ok(InputEvent::None)
    );
  }

  #[test]
  fn the_dpad_is_a_hat_and_the_middle_is_no_ones_end_of_it() {
    assert_eq!(
      translate(
        DeviceKind::Pad,
        EventType::ABSOLUTE,
        AbsoluteAxisCode::ABS_HAT0Y.0,
        -1
      ),
      Ok(InputEvent::Pressed {
        button: "DPadUp",
        direction: Direction::Down
      })
    );
    assert_eq!(
      translate(
        DeviceKind::Pad,
        EventType::ABSOLUTE,
        AbsoluteAxisCode::ABS_HAT0Y.0,
        0
      ),
      Ok(InputEvent::None)
    );
  }

  #[test]
  fn a_stick_is_nothing_here_and_is_read_where_a_range_is_known() {
    assert_eq!(
      translate(
        DeviceKind::Pad,
        EventType::ABSOLUTE,
        AbsoluteAxisCode::ABS_RX.0,
        20000
      ),
      Ok(InputEvent::None)
    );
  }

  #[test]
  fn a_trigger_is_held_rather_than_pressed() {
    assert_eq!(
      translate(DeviceKind::Pad, EventType::KEY, KeyCode::BTN_TL2.0, 1),
      Ok(InputEvent::Trigger {
        trigger: "LeftTrigger",
        direction: Direction::Down
      }),
      "a layer held is not a button with no name"
    );
  }

  #[test]
  fn a_trigger_pulled_is_said_with_how_far_and_left_to_the_reader_to_weigh() {
    assert_eq!(
      translate(
        DeviceKind::Pad,
        EventType::ABSOLUTE,
        AbsoluteAxisCode::ABS_Z.0,
        900
      ),
      Ok(InputEvent::Pulled {
        trigger: "LeftTrigger",
        value: 900
      }),
      "a trigger is not a hat, and is not nothing"
    );
    assert_eq!(
      translate(
        DeviceKind::Pad,
        EventType::ABSOLUTE,
        AbsoluteAxisCode::ABS_RZ.0,
        0
      ),
      Ok(InputEvent::Pulled {
        trigger: "RightTrigger",
        value: 0
      })
    );
  }

  #[test]
  fn a_key_off_a_keyboard_someone_plugged_in_is_a_key_and_not_a_button() {
    assert_eq!(
      translate(DeviceKind::Typing, EventType::KEY, KeyCode::KEY_I.0, 1),
      Ok(InputEvent::Typed {
        code: KeyCode::KEY_I.0,
        direction: Direction::Down
      })
    );
    assert_eq!(
      translate(DeviceKind::Typing, EventType::KEY, KeyCode::KEY_F22.0, 1),
      Ok(InputEvent::Typed {
        code: KeyCode::KEY_F22.0,
        direction: Direction::Down
      }),
      "a paddle's key is a paddle only on the device the paddles arrive on"
    );
  }

  #[test]
  fn a_finger_is_not_a_press() {
    assert_eq!(
      translate(DeviceKind::Touch, EventType::KEY, KeyCode::BTN_TOUCH.0, 1),
      Ok(InputEvent::None)
    );
    assert_eq!(
      translate(
        DeviceKind::Touch,
        EventType::ABSOLUTE,
        AbsoluteAxisCode::ABS_X.0,
        300
      ),
      Ok(InputEvent::None)
    );
  }

  #[test]
  fn a_sync_is_nothing() {
    assert_eq!(
      translate(DeviceKind::Pad, EventType::SYNCHRONIZATION, 0, 0),
      Ok(InputEvent::None)
    );
  }
}
