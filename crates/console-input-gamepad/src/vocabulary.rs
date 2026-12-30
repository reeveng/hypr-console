//! The names of the things on the front of the machine, and what they are.
//!
//! Two vocabularies meet here. One is the Legion Go's, the names a person uses
//! for what their thumbs are on, and the names InputPlumber's profiles are
//! written in. The other is the kernel's, the codes that come out of a device.
//! Everything that has to cross between them crosses here, once, so that a
//! button called X in a profile and a button called X in a test are the same
//! button.
//!
//! The face buttons are the trap. On this device the one labelled X is
//! BTN_NORTH and the one labelled Y is BTN_WEST, which is not what either name
//! suggests and not what most pads do. It is written down here rather than
//! remembered.
//!
//! Keys are here for one reason and it is worth knowing before someone widens
//! it. InputPlumber holds a keyboard of its own, and a chord sent to it is a
//! key event from a real device -- which is the only way anything here can
//! press a key the compositor's binds will answer, because a Wayland client
//! typing at the compositor is not a keyboard and Hyprland does not match a
//! bind against one. `wtype` was tried and it fires nothing, by keysym or by
//! code, with a delay or without.
//!
//! The modifiers are written down because their names are the binding table's
//! and their capabilities are InputPlumber's, and neither is derivable from the
//! other. A single letter or digit is derivable -- InputPlumber spells it
//! uppercase after `Keyboard:Key` -- so it is spelled rather than tabulated,
//! and anything that is neither is answered with nothing rather than a guess.

use std::str::FromStr;

use console_core_never::Never;
use console_core_schema::{Effect, first_by_key};
use console_core_words::Words;
use console_input_event_devices::{AbsoluteAxisCode, KeyCode};

use crate::GamepadError;

pub const BUTTON: &str = "Gamepad:Button:";
pub const AXIS: &str = "Gamepad:Axis:";
pub const TRIGGER: &str = "Gamepad:Trigger:";
pub const KEY: &str = "Keyboard:Key";

pub fn button_of(capability: &str) -> Result<Option<&str>, Never> {
  Ok(capability.strip_prefix(BUTTON))
}

pub fn capability_of(button: &str) -> Result<String, Never> {
  Ok(format!("{BUTTON}{button}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
#[schema(spoken, profile)]
pub enum Button {
  #[words(spoken = "a", profile = "South")]
  A,
  #[words(spoken = "b", profile = "East")]
  B,
  #[words(spoken = "x", profile = "North")]
  X,
  #[words(spoken = "y", profile = "West")]
  Y,
  #[words(spoken = "dpad-up", profile = "DPadUp")]
  DpadUp,
  #[words(spoken = "dpad-down", profile = "DPadDown")]
  DpadDown,
  #[words(spoken = "dpad-left", profile = "DPadLeft")]
  DpadLeft,
  #[words(spoken = "dpad-right", profile = "DPadRight")]
  DpadRight,
  #[words(spoken = "l1", profile = "LeftBumper")]
  LeftBumper,
  #[words(spoken = "r1", profile = "RightBumper")]
  RightBumper,
  #[words(spoken = "l3", profile = "LeftStick")]
  LeftStick,
  #[words(spoken = "r3", profile = "RightStick")]
  RightStick,
  #[words(spoken = "menu", profile = "Start")]
  Menu,
  #[words(spoken = "view", profile = "Select")]
  View,
  #[words(spoken = "legion-left", profile = "Guide")]
  LegionLeft,
  #[words(spoken = "legion-right", profile = "QuickAccess")]
  LegionRight,
  #[words(spoken = "keyboard", profile = "Keyboard")]
  Keyboard,
  #[words(spoken = "left-paddle-top", profile = "LeftPaddle1")]
  LeftPaddleTop,
  #[words(spoken = "left-paddle-bottom", profile = "LeftPaddle2")]
  LeftPaddleBottom,
  #[words(spoken = "right-paddle-top", profile = "RightPaddle1")]
  RightPaddleTop,
  #[words(spoken = "right-paddle-bottom", profile = "RightPaddle2")]
  RightPaddleBottom,
  #[words(spoken = "quick-access-2", profile = "QuickAccess2")]
  QuickAccess2,
  #[words(spoken = "right-paddle-3", profile = "RightPaddle3")]
  RightPaddle3,
}

impl Button {
  #[doc = "Accept profile names first and the spoken spelling as a fallback."]
  pub fn from_name(name: &str) -> Result<Option<Self>, Never> {
    let Ok(profile) = Self::from_profile(name);

    match profile {
      Some(button) => Ok(Some(button)),
      None => Self::from_spoken(name),
    }
  }
}

pub const AXES: [(&str, &str); 2] = [("left-stick", "LeftStick"), ("right-stick", "RightStick")];

pub const MODIFIERS: [(&str, &str); 4] = [
  ("super", "LeftMeta"),
  ("shift", "LeftShift"),
  ("ctrl", "LeftCtrl"),
  ("alt", "LeftAlt"),
];

pub fn key_capability(name: &str) -> Result<Option<String>, Never> {
  let Ok(held) = lookup(&MODIFIERS, name);

  match held {
    Some(named) => return Ok(Some(format!("{KEY}{named}"))),
    None => {}
  }

  let mut letters = name.chars();

  let one = match (letters.next(), letters.next()) {
    (Some(one), None) => one,
    (Some(_), Some(_)) | (None, _) => return Ok(None),
  };

  Ok(match one {
    '0'..='9' | 'A'..='Z' | 'a'..='z' => Some(format!("{KEY}{}", one.to_ascii_uppercase())),
    _ => None,
  })
}

pub const TRIGGERS: [(&str, &str); 2] = [("l2", "LeftTrigger"), ("r2", "RightTrigger")];

pub const GAMEPAD_CODES: [(&str, KeyCode); 11] = [
  ("South", KeyCode::BTN_SOUTH),
  ("East", KeyCode::BTN_EAST),
  ("North", KeyCode::BTN_NORTH),
  ("West", KeyCode::BTN_WEST),
  ("Start", KeyCode::BTN_START),
  ("Select", KeyCode::BTN_SELECT),
  ("Guide", KeyCode::BTN_MODE),
  ("LeftBumper", KeyCode::BTN_TL),
  ("RightBumper", KeyCode::BTN_TR),
  ("LeftStick", KeyCode::BTN_THUMBL),
  ("RightStick", KeyCode::BTN_THUMBR),
];

pub const MOUSE_CODES: [(&str, KeyCode); 3] = [
  ("Left", KeyCode::BTN_LEFT),
  ("Right", KeyCode::BTN_RIGHT),
  ("Middle", KeyCode::BTN_MIDDLE),
];

pub const AXIS_CODES: [(&str, (AbsoluteAxisCode, AbsoluteAxisCode)); 2] = [
  (
    "LeftStick",
    (AbsoluteAxisCode::ABS_X, AbsoluteAxisCode::ABS_Y),
  ),
  (
    "RightStick",
    (AbsoluteAxisCode::ABS_RX, AbsoluteAxisCode::ABS_RY),
  ),
];

pub const TRIGGER_CODES: [(&str, AbsoluteAxisCode); 2] = [
  ("LeftTrigger", AbsoluteAxisCode::ABS_Z),
  ("RightTrigger", AbsoluteAxisCode::ABS_RZ),
];

pub const HAT_CODES: [(&str, (AbsoluteAxisCode, i32)); 4] = [
  ("DPadUp", (AbsoluteAxisCode::ABS_HAT0Y, -1)),
  ("DPadDown", (AbsoluteAxisCode::ABS_HAT0Y, 1)),
  ("DPadLeft", (AbsoluteAxisCode::ABS_HAT0X, -1)),
  ("DPadRight", (AbsoluteAxisCode::ABS_HAT0X, 1)),
];

pub fn hat_code(name: &str) -> Result<Option<(AbsoluteAxisCode, i32)>, Never> {
  lookup(&HAT_CODES, name)
}

pub const TRIGGER_BUTTONS: [(&str, KeyCode); 2] = [
  ("LeftTrigger", KeyCode::BTN_TL2),
  ("RightTrigger", KeyCode::BTN_TR2),
];

fn lookup<'a, T: Copy>(table: &'a [(&'a str, T)], name: &str) -> Result<Option<T>, Never> {
  let Ok(row) = first_by_key(table, name, |entry| entry.0).run(&mut ());
  Ok(row.map(|(_, value)| *value))
}

pub fn gamepad_code(name: &str) -> Result<Option<KeyCode>, Never> {
  lookup(&GAMEPAD_CODES, name)
}

pub fn mouse_code(name: &str) -> Result<Option<KeyCode>, Never> {
  lookup(&MOUSE_CODES, name)
}

pub fn axis_codes(name: &str) -> Result<Option<(AbsoluteAxisCode, AbsoluteAxisCode)>, Never> {
  lookup(&AXIS_CODES, name)
}

pub fn trigger_code(name: &str) -> Result<Option<AbsoluteAxisCode>, Never> {
  lookup(&TRIGGER_CODES, name)
}

pub fn trigger_button(name: &str) -> Result<Option<KeyCode>, Never> {
  lookup(&TRIGGER_BUTTONS, name)
}

pub fn trigger_of_axis(code: u16) -> Result<Option<&'static str>, Never> {
  let Ok(row) =
    first_by_key(&TRIGGER_CODES, &AbsoluteAxisCode(code), |entry| &entry.1).run(&mut ());
  Ok(row.map(|(name, _)| *name))
}

pub fn trigger_of_button(code: u16) -> Result<Option<&'static str>, Never> {
  let Ok(row) = first_by_key(&TRIGGER_BUTTONS, &KeyCode(code), |entry| &entry.1).run(&mut ());
  Ok(row.map(|(name, _)| *name))
}

pub fn trigger_spoken(named: &str) -> Result<Option<&'static str>, Never> {
  let Ok(row) = first_by_key(&TRIGGERS, named, |entry| entry.1).run(&mut ());
  Ok(row.map(|(name, _)| *name))
}

pub fn axis_named(spoken: &str) -> Result<&str, Never> {
  let named = lookup(&AXES, spoken)?;

  Ok(match named {
    Some(named_2) => named_2,
    None => spoken,
  })
}

pub fn trigger_named(spoken: &str) -> Result<&str, Never> {
  let named = lookup(&TRIGGERS, spoken)?;

  Ok(match named {
    Some(named_2) => named_2,
    None => spoken,
  })
}

pub fn is_trigger(spoken: &str) -> Result<Names, Never> {
  let trigger = lookup(&TRIGGERS, spoken)?;

  Ok(trigger.map_or(Names::AButton, |_| Names::ATrigger))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
  ATrigger,
  AButton,
}

pub fn key_code(name: &str) -> Result<KeyCode, GamepadError> {
  let tail = name
    .strip_prefix("Key")
    .ok_or_else(|| GamepadError::NotAKeyName(name.to_string()))?;

  KeyCode::from_str(&format!("KEY_{}", tail.to_uppercase()))
    .map_err(|_| GamepadError::NoSuchKey(name.to_string()))
}

pub fn button_name(spoken: &str) -> Result<&'static str, GamepadError> {
  let Ok(found) = Button::from_spoken(spoken);
  let button = found.ok_or_else(|| GamepadError::NoSuchButton(spoken.to_string()))?;
  let Ok(name) = button.profile();
  Ok(name)
}

pub fn spoken_for(profile_name: &str) -> Result<&str, Never> {
  let Ok(found) = Button::from_profile(profile_name);

  match found {
    Some(button) => button.spoken(),
    None => Ok(profile_name),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn both_button_schemas_round_trip_through_the_same_kind() {
    use console_core_schema::{Codec, laws};

    for button in Button::VARIANTS {
      let Ok(spoken) = button.spoken();
      let Ok(profile) = button.profile();

      assert_eq!(Button::from_spoken(spoken), Ok(Some(*button)));
      assert_eq!(Button::from_profile(profile), Ok(Some(*button)));
      assert_eq!(laws::round_trip(&Button::SPOKEN_SCHEMA, button), Ok(()));
      assert_eq!(laws::round_trip(&Button::PROFILE_SCHEMA, button), Ok(()));
      assert_eq!(
        Button::PROFILE_SCHEMA
          .translate(profile, &Button::SPOKEN_SCHEMA)
          .as_deref(),
        Ok(spoken)
      );
    }
  }

  #[test]
  fn the_face_buttons_are_not_where_their_names_suggest() -> Result<(), GamepadError> {
    let x = button_name("x")?;
    let y = button_name("y")?;

    assert_eq!(gamepad_code(x), Ok(Some(KeyCode::BTN_NORTH)));
    assert_eq!(gamepad_code(y), Ok(Some(KeyCode::BTN_WEST)));

    Ok(())
  }

  #[test]
  fn the_dpad_is_a_hat() {
    assert_eq!(gamepad_code("DPadUp"), Ok(None));
    assert_eq!(
      hat_code("DPadUp"),
      Ok(Some((AbsoluteAxisCode::ABS_HAT0Y, -1)))
    );
    assert_eq!(
      hat_code("DPadRight"),
      Ok(Some((AbsoluteAxisCode::ABS_HAT0X, 1)))
    );
  }

  #[test]
  fn only_a_button_is_a_button() {
    assert_eq!(button_of("Gamepad:Button:South"), Ok(Some("South")));
    assert_eq!(button_of("Gamepad:Axis:LeftStick"), Ok(None));
    assert_eq!(
      capability_of("South"),
      Ok("Gamepad:Button:South".to_string())
    );
  }

  #[test]
  fn a_button_crosses_both_ways() -> Result<(), GamepadError> {
    let button = button_name("legion-right")?;

    assert_eq!(button, "QuickAccess");
    assert_eq!(spoken_for("QuickAccess"), Ok("legion-right"));

    Ok(())
  }

  #[test]
  fn a_name_nothing_calls_a_button_says_what_the_buttons_are() {
    let fault = button_name("triangle").expect_err("no such button");
    let said = fault.to_string();

    for needle in ["triangle", "dpad-up"] {
      assert!(said.contains(needle), "{said}");
    }
  }

  #[test]
  fn a_profile_name_nothing_speaks_for_is_left_as_it_is() {
    assert_eq!(spoken_for("LeftPaddle3"), Ok("LeftPaddle3"));
  }

  #[test]
  fn a_key_is_the_same_name_in_capitals() -> Result<(), GamepadError> {
    let page_up = key_code("KeyPageUp")?;
    let f13 = key_code("KeyF13")?;

    assert_eq!(page_up, KeyCode::KEY_PAGEUP);
    assert_eq!(f13, KeyCode::KEY_F13);

    Ok(())
  }

  #[test]
  fn something_that_is_not_a_key_says_so_rather_than_guessing() {
    assert!(matches!(
      key_code("South"),
      Err(GamepadError::NotAKeyName(_))
    ));
    assert!(matches!(
      key_code("KeyNotAKey"),
      Err(GamepadError::NoSuchKey(_))
    ));
  }
}
