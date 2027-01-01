//! The pad and the keys, read the way the kernel hands them over.
//!
//! Nothing that maps the pad is running down here -- InputPlumber may or may
//! not be up, and the desktop's own daemon certainly is not -- so every event
//! node is read and a press means the same thing whichever of them it came
//! out of. The d-pad arrives as a hat from the pad InputPlumber makes and as
//! buttons from one it has not claimed, and a keyboard plugged in by somebody
//! who has one arrives as arrows; all three are the same four directions. A
//! is Enter and B is Backspace, for the same reason.

use alloc::vec::Vec;

use console_core_never::Never;

use crate::codes::{AbsoluteAxisCode, EventType};
use crate::event::{InputEvent, events};
use crate::keys::KeyCode;

const PRESSED: i32 = 1;
const REPEATED: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonPress {
  Up,
  Down,
  Left,
  Right,
  Choose,
  Back,
}

pub enum ButtonAction {
  Movement(Movement),
  Selection(Selection),
}

pub enum Movement {
  Up,
  Down,
  Left,
  Right,
}

pub enum Selection {
  Choose,
  Back,
}

impl From<ButtonPress> for ButtonAction {
  fn from(message: ButtonPress) -> Self {
    match message {
      ButtonPress::Up => Self::Movement(Movement::Up),
      ButtonPress::Down => Self::Movement(Movement::Down),
      ButtonPress::Left => Self::Movement(Movement::Left),
      ButtonPress::Right => Self::Movement(Movement::Right),
      ButtonPress::Choose => Self::Selection(Selection::Choose),
      ButtonPress::Back => Self::Selection(Selection::Back),
    }
  }
}

pub fn decode_presses(read: &[u8]) -> Result<Vec<ButtonPress>, Never> {
  let Ok(read_2) = events(read);

  Ok(
    read_2
      .iter()
      .flat_map(|event| {
        let Ok(press) = to_button_press(event);

        press
      })
      .collect(),
  )
}

fn to_button_press(event: &InputEvent) -> Result<Option<ButtonPress>, Never> {
  match (event.kind, event.code, event.value) {
    (EventType::KEY, code, PRESSED | REPEATED) => key_press(KeyCode(code), event.value),
    (EventType::ABSOLUTE, code, value) => to_button_press_for_code(code, value),
    _ => Ok(None),
  }
}

fn key_press(code: KeyCode, value: i32) -> Result<Option<ButtonPress>, Never> {
  Ok(match (code, value) {
    (KeyCode::KEY_ENTER | KeyCode::BTN_SOUTH, PRESSED) => Some(ButtonPress::Choose),
    (KeyCode::KEY_BACKSPACE | KeyCode::KEY_ESC | KeyCode::BTN_EAST, PRESSED) => {
      Some(ButtonPress::Back)
    }
    _ => return directional_key(code),
  })
}

fn directional_key(code: KeyCode) -> Result<Option<ButtonPress>, Never> {
  Ok(match code {
    KeyCode::KEY_UP | KeyCode::BTN_DPAD_UP => Some(ButtonPress::Up),
    KeyCode::KEY_DOWN | KeyCode::BTN_DPAD_DOWN => Some(ButtonPress::Down),
    KeyCode::KEY_LEFT | KeyCode::BTN_DPAD_LEFT => Some(ButtonPress::Left),
    KeyCode::KEY_RIGHT | KeyCode::BTN_DPAD_RIGHT => Some(ButtonPress::Right),
    _ => None,
  })
}

fn to_button_press_for_code(code: u16, value: i32) -> Result<Option<ButtonPress>, Never> {
  Ok(match (AbsoluteAxisCode(code), value) {
    (AbsoluteAxisCode::ABS_HAT0Y, -1) => Some(ButtonPress::Up),
    (AbsoluteAxisCode::ABS_HAT0Y, 1) => Some(ButtonPress::Down),
    (AbsoluteAxisCode::ABS_HAT0X, -1) => Some(ButtonPress::Left),
    (AbsoluteAxisCode::ABS_HAT0X, 1) => Some(ButtonPress::Right),
    _ => None,
  })
}

#[cfg(test)]
mod tests {
  use alloc::boxed::Box;
  use alloc::vec;

  use super::*;
  use core::error::Error;

  fn events(every: &[(EventType, u16, i32)]) -> Result<Vec<u8>, Never> {
    let mut read = Vec::new();

    for (kind, code, value) in every {
      let Ok(bytes) = InputEvent {
        kind: *kind,
        code: *code,
        value: *value,
      }
      .bytes();

      read.extend(bytes);
    }

    Ok(read)
  }

  #[test]
  fn the_hat_the_pad_buttons_and_the_arrows_are_one_direction() {
    let Ok(read) = events(&[
      (EventType::ABSOLUTE, AbsoluteAxisCode::ABS_HAT0Y.0, 1),
      (EventType::KEY, KeyCode::BTN_DPAD_DOWN.0, PRESSED),
      (EventType::KEY, KeyCode::KEY_DOWN.0, PRESSED),
    ]);
    let Ok(presses) = decode_presses(&read);

    assert_eq!(
      presses,
      vec![ButtonPress::Down, ButtonPress::Down, ButtonPress::Down]
    );
  }

  #[test]
  fn letting_go_is_not_a_press() {
    let Ok(read) = events(&[
      (EventType::KEY, KeyCode::BTN_SOUTH.0, 0),
      (EventType::ABSOLUTE, AbsoluteAxisCode::ABS_HAT0Y.0, 0),
    ]);
    let Ok(presses) = decode_presses(&read);

    assert_eq!(presses, Vec::new());
  }

  #[test]
  fn a_held_choice_is_chosen_once() {
    let Ok(read) = events(&[
      (EventType::KEY, KeyCode::BTN_SOUTH.0, PRESSED),
      (EventType::KEY, KeyCode::BTN_SOUTH.0, REPEATED),
    ]);
    let Ok(presses) = decode_presses(&read);

    assert_eq!(presses, vec![ButtonPress::Choose]);
  }

  #[test]
  fn a_torn_event_is_not_read() -> Result<(), Box<dyn Error>> {
    let Ok(whole) = events(&[(EventType::KEY, KeyCode::BTN_SOUTH.0, PRESSED)]);
    let torn = match whole.split_last() {
      Some((_, torn)) => torn,
      None => return Err(Box::from("an event with nothing in it")),
    };
    let Ok(presses) = decode_presses(torn);

    assert_eq!(presses, Vec::new());

    Ok(())
  }
}
