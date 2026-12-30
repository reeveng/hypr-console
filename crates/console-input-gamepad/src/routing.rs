//! How each button reaches the daemon: one button, one thing that arrives.
//!
//! The profile used to say what a button meant. It says what a button *is*
//! now, and nothing else: every button on the front and back of the machine
//! goes to something the daemon can tell apart from every other button, and
//! what any of it means is decided in one table by the one program that can
//! see the screen, the layers and the person's own answers.
//!
//! Three ways to arrive, because the emulated pad can say some of it and not
//! the rest.
//!
//!   * The face buttons, the shoulders, the stick presses and the three named
//!     buttons on the front pass through as themselves. They are gamepad
//!     buttons and InputPlumber has a name for each.
//!   * The d-pad arrives as the hat it is. A hat is two axes with three
//!     positions each, which is four buttons, and the daemon reads them as
//!     four buttons.
//!   * The paddles, Legion right, the button with a keyboard drawn on it and X
//!     arrive as keys. The first four because the emulated pad has four
//!     interchangeable paddle codes and nothing anywhere records which paddle
//!     is which -- guessing it once put the brightness on the wrong side of
//!     the machine. X because the on-screen keyboard's own fork reads the pad
//!     for `North` and toggles itself on it, and a press that both toggled the
//!     keyboard and told the daemon to toggle it would open and shut it in one
//!     press.
//!
//! The keys are F13 to F22, without F18. Nothing on a real keyboard sends
//! them, nothing in this desktop, GTK or the compositor binds them, and none
//! of them types a letter into whatever holds the focus -- which matters more
//! here than it did when only the paddles used them, because now every press
//! of those buttons sends one.
//!
//! F18 is the hole in the run, and it is deliberate. A panel listens for F18
//! as "what else can be done with this row", so it is the one function key in
//! the range that means something to something. A button routed onto it would
//! be a button that opened the row menu wherever a panel was up.

use console_core_never::Never;
use console_core_schema::{
  Effect, Equivalence, Identity, Schema, Selection, first_by_key, select_first,
};
use console_input_event_devices::{AbsoluteAxisCode, KeyCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrives {
  Pad(KeyCode),
  Keys(KeyCode),
  Hat(AbsoluteAxisCode, i32),
}

pub const ROUTE: [(&str, Arrives); 23] = [
  ("South", Arrives::Pad(KeyCode::BTN_SOUTH)),
  ("East", Arrives::Pad(KeyCode::BTN_EAST)),
  ("West", Arrives::Pad(KeyCode::BTN_WEST)),
  ("LeftBumper", Arrives::Pad(KeyCode::BTN_TL)),
  ("RightBumper", Arrives::Pad(KeyCode::BTN_TR)),
  ("LeftStick", Arrives::Pad(KeyCode::BTN_THUMBL)),
  ("RightStick", Arrives::Pad(KeyCode::BTN_THUMBR)),
  ("Start", Arrives::Pad(KeyCode::BTN_START)),
  ("Select", Arrives::Pad(KeyCode::BTN_SELECT)),
  ("Guide", Arrives::Pad(KeyCode::BTN_MODE)),
  ("DPadUp", Arrives::Hat(AbsoluteAxisCode::ABS_HAT0Y, -1)),
  ("DPadDown", Arrives::Hat(AbsoluteAxisCode::ABS_HAT0Y, 1)),
  ("DPadLeft", Arrives::Hat(AbsoluteAxisCode::ABS_HAT0X, -1)),
  ("DPadRight", Arrives::Hat(AbsoluteAxisCode::ABS_HAT0X, 1)),
  ("LeftPaddle1", Arrives::Keys(KeyCode::KEY_F13)),
  ("LeftPaddle2", Arrives::Keys(KeyCode::KEY_F14)),
  ("RightPaddle1", Arrives::Keys(KeyCode::KEY_F15)),
  ("RightPaddle2", Arrives::Keys(KeyCode::KEY_F16)),
  ("QuickAccess", Arrives::Keys(KeyCode::KEY_F17)),
  ("QuickAccess2", Arrives::Keys(KeyCode::KEY_F19)),
  ("RightPaddle3", Arrives::Keys(KeyCode::KEY_F20)),
  ("Keyboard", Arrives::Keys(KeyCode::KEY_F21)),
  ("North", Arrives::Keys(KeyCode::KEY_F22)),
];

pub(crate) fn button_candidate(capability: &str) -> Result<Option<&str>, Never> {
  let Ok(named) = crate::vocabulary::button_of(capability);
  Ok(named.and_then(|button| {
    match (
      button.strip_suffix("Trigger"),
      button.strip_suffix("StickTouch"),
    ) {
      (None, None) => Some(button),
      (Some(_), _) | (_, Some(_)) => None,
    }
  }))
}

pub fn arrives(profile_name: &str) -> Result<Option<Arrives>, Never> {
  let Ok(row) = first_by_key(&ROUTE, profile_name, |entry| entry.0).run(&mut ());
  Ok(row.map(|(_, how)| *how))
}

fn button_for(arrival: Arrives) -> Result<Option<&'static str>, Never> {
  let Ok(row) = first_by_key(&ROUTE, &arrival, |entry| &entry.1).run(&mut ());
  Ok(row.map(|(named, _)| *named))
}

pub fn button_of_key(code: u16) -> Result<Option<&'static str>, Never> {
  button_for(Arrives::Keys(KeyCode(code)))
}

pub fn button_of_pad(code: u16) -> Result<Option<&'static str>, Never> {
  button_for(Arrives::Pad(KeyCode(code)))
}

pub fn button_of_hat(code: u16, value: i32) -> Result<Option<&'static str>, Never> {
  button_for(Arrives::Hat(AbsoluteAxisCode(code), value))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hat {
  Axis,
  NotAnAxis,
}

impl Arrives {
  #[must_use = "run the selection to check the hat axis"]
  fn hat_on(self, axis: AbsoluteAxisCode) -> impl Effect<Selection<Hat>, Never, ()> {
    move |_: &mut ()| match self {
      Self::Keys(_) | Self::Pad(_) => Ok(Selection::Skip),
      Self::Hat(candidate, _) => {
        let Ok(relation) = Identity::SCHEMA.equivalent(&candidate, &axis);

        Ok(match relation {
          Equivalence::Equal => Selection::Take(Hat::Axis),
          Equivalence::Different => Selection::Skip,
        })
      }
    }
  }
}

pub fn is_hat(code: u16) -> Result<Hat, Never> {
  let axis = AbsoluteAxisCode(code);
  let Ok(found) = select_first(&ROUTE, |(_, arrival)| arrival.hat_on(axis)).run(&mut ());

  Ok(match found {
    Some(hat) => hat,
    None => Hat::NotAnAxis,
  })
}

pub fn mapping_for(profile_name: &str) -> Result<Option<String>, Never> {
  let Ok(how) = arrives(profile_name);

  let arrival = match how {
    Some(arrival) => arrival,
    None => return Ok(None),
  };

  mapping(profile_name, arrival)
}

fn mapping(profile_name: &str, arrival: Arrives) -> Result<Option<String>, Never> {
  let (said, target) = match arrival {
    Arrives::Keys(key) => {
      let Ok(named) = key_named(key);

      let key_name = match named {
        Some(key_name) => key_name,
        None => return Ok(None),
      };

      (
        format!("as {key_name}"),
        format!("      - keyboard: {key_name}\n"),
      )
    }
    Arrives::Pad(_) => (
      "as itself".to_string(),
      format!("      - gamepad:\n          button: {profile_name}\n"),
    ),
    Arrives::Hat(_, _) => (
      "as one end of the hat".to_string(),
      format!("      - gamepad:\n          button: {profile_name}\n"),
    ),
  };

  Ok(Some(format!(
    "  - name: {profile_name} - {said}\n\
         \x20   source_event:\n      gamepad:\n        button: {profile_name}\n\
         \x20   target_events:\n{target}\n"
  )))
}

fn key_named(key: KeyCode) -> Result<Option<String>, Never> {
  let said = format!("{key:?}");

  let tail = match said.strip_prefix("KEY_") {
    Some(tail) => tail,
    None => return Ok(None),
  };

  let mut letters = tail.chars();

  let first = match letters.next() {
    Some(first) => first,
    None => return Ok(None),
  };

  Ok(Some(format!(
    "Key{}{}",
    first,
    letters.as_str().to_lowercase()
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::GamepadError;
  use crate::vocabulary::{Button, key_code};

  #[test]
  fn every_button_this_desktop_names_arrives_somewhere() {
    for button in Button::VARIANTS {
      let Ok(spoken) = button.spoken();
      let Ok(profile_name) = button.profile();
      let Ok(arrives) = arrives(profile_name);

      assert!(
        arrives.is_some(),
        "{spoken} ({profile_name}) arrives nowhere"
      );
    }
  }

  #[test]
  fn every_route_decodes_in_its_own_device_namespace() {
    for (profile, arrival) in ROUTE {
      assert_eq!(button_for(arrival), Ok(Some(profile)));

      match arrival {
        Arrives::Hat(axis, value) => {
          assert_eq!(is_hat(axis.0), Ok(Hat::Axis));
          assert_eq!(
            crate::vocabulary::hat_code(profile),
            Ok(Some((axis, value)))
          );
        }
        Arrives::Pad(_) | Arrives::Keys(_) => {}
      }
    }

    assert_eq!(button_of_pad(KeyCode::KEY_F22.0), Ok(None));
    assert_eq!(button_of_key(KeyCode::BTN_SOUTH.0), Ok(None));
    assert_eq!(is_hat(AbsoluteAxisCode::ABS_X.0), Ok(Hat::NotAnAxis));
  }

  #[test]
  fn no_two_buttons_arrive_the_same_way() {
    let mut every: Vec<String> = ROUTE.iter().map(|(_, how)| format!("{how:?}")).collect();

    every.sort();

    let mut once = every.clone();

    once.dedup();

    assert_eq!(once, every);
  }

  #[test]
  fn a_press_is_read_back_as_the_button_it_came_from() {
    assert_eq!(button_of_key(KeyCode::KEY_F13.0), Ok(Some("LeftPaddle1")));
    assert_eq!(button_of_pad(KeyCode::BTN_SOUTH.0), Ok(Some("South")));
    assert_eq!(
      button_of_hat(AbsoluteAxisCode::ABS_HAT0Y.0, -1),
      Ok(Some("DPadUp"))
    );
    assert_eq!(
      button_of_hat(AbsoluteAxisCode::ABS_HAT0Y.0, 0),
      Ok(None),
      "the middle is no button"
    );
  }

  #[test]
  fn every_key_is_named_in_a_way_both_ends_know() -> Result<(), GamepadError> {
    let keys = ROUTE.iter().flat_map(|(_, how)| match how {
      Arrives::Keys(key) => Some(*key),
      Arrives::Pad(_) | Arrives::Hat(_, _) => None,
    });

    for key in keys {
      let Ok(named) = key_named(key);
      let said = named.ok_or(GamepadError::NotFound("a name for a key"))?;
      let code = key_code(&said)?;

      assert_eq!(code, key, "{said}");
    }

    Ok(())
  }

  #[test]
  fn a_button_is_routed_as_a_key_or_as_itself() -> Result<(), GamepadError> {
    let Ok(paddle_mapping) = mapping_for("LeftPaddle1");
    let paddle = paddle_mapping.ok_or(GamepadError::NotFound("a mapping for the paddle"))?;

    assert!(paddle.contains("button: LeftPaddle1"), "{paddle}");
    assert!(paddle.contains("- keyboard: KeyF13"), "{paddle}");
    assert!(paddle.contains("LeftPaddle1 - as KeyF13"), "{paddle}");

    let Ok(face_mapping) = mapping_for("South");
    let face = face_mapping.ok_or(GamepadError::NotFound("a mapping for the face button"))?;

    assert!(
      face.contains("- gamepad:\n          button: South"),
      "{face}"
    );
    assert!(face.contains("South - as itself"), "{face}");
    assert_eq!(mapping_for("NoSuchButton"), Ok(None));

    Ok(())
  }
}
