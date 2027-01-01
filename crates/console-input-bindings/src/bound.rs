//! A binding: which input, what is held, and the one thing pressed.
//!
//! It used to be a trigger and a button, and the trigger was the only thing
//! that could be held because a trigger is the only thing on this machine with
//! nothing of its own on it. That shape could not say `left-paddle-top +
//! right-paddle-top`, and it could not say anything at all about a keyboard,
//! so the two hands this desktop can be driven with were described in two
//! places -- one of them a table three programs read, the other a list of
//! `hl.bind` lines nothing checked.
//!
//! What is held is a set now, and the input is part of the answer. Everything
//! else follows from that: `fits` is a subset question, so a chord beats the
//! bare press of the same button by holding more, and a job with nothing on
//! this input is a job the other input may still reach.
//!
//! ## The button on the way into a chord
//!
//! Pressing the top left paddle and then the top right one is two presses, and
//! the first of them is a press. If the first button has a job of its own it
//! does that job, and no reading of the second press can undo it. The way that
//! is not true of `l2 + x` is that a trigger has no job at all, which is what
//! made the layers work and is not a property of buttons in general.
//!
//! Nothing here refuses that, because a timer is the only thing that could and
//! a duration is an assumption this tree does not make (`console-operating-system-waiting` is
//! the argument, EXPLICIT021 is the rule). What happens instead is that the
//! card says it: binding a chord over a button that plays something says which
//! job still happens on the way in, in the same breath as saying where the job
//! went.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_schema::{Codec, Equivalence, Identity, Schema};
use console_core_words::Words;
use console_input_event_devices::KeyCode;
use console_input_gamepad::devices::Has;
use console_input_gamepad::front::Front;
use console_input_gamepad::vocabulary::{self, Names};

use crate::Unbound;
use crate::keys::{self, KeyKind};

pub const NOTHING: &str = "";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Words)]
#[schema(word)]
pub enum Input {
  #[words(word = "pad", says = "Controller")]
  Pad,
  #[words(word = "keyboard", says = "Keyboard")]
  Keyboard,
}

impl Input {
  #[doc = "Select rows by their input, preserving priority for both defaults and edited chords."]
  pub fn select<T>(
    self,
    rows: &[T],
    input: fn(&T) -> Self,
  ) -> Result<impl Iterator<Item = &T> + Clone, Never> {
    Ok(rows.iter().flat_map(
      move |row| match Self::SCHEMA.equivalence_of_valid(&input(row), &self) {
        Ok(Equivalence::Equal) => Some(row),
        Ok(Equivalence::Different) => None,
      },
    ))
  }
}

pub const EVERY: [Input; 2] = [Input::Pad, Input::Keyboard];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Played {
  ByAPress,
  ByNothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fits {
  Yes,
  No,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Binding {
  pub on: Input,
  pub held: Vec<String>,
  pub pressed: String,
}

impl Binding {
  pub fn pad(button: &str) -> Result<Self, Never> {
    Ok(Binding {
      on: Input::Pad,
      held: Vec::new(),
      pressed: button.to_string(),
    })
  }

  pub fn chord(on: Input, held: &[&str], pressed: &str) -> Result<Self, Never> {
    Ok(Binding {
      on,
      held: held.iter().map(|word| (*word).to_string()).collect(),
      pressed: pressed.to_string(),
    })
  }

  pub fn unbound() -> Result<Self, Never> {
    Binding::pad(NOTHING)
  }

  pub fn played(&self) -> Result<Played, Never> {
    Ok(match self.pressed.len() {
      0 => Played::ByNothing,
      1.. => Played::ByAPress,
    })
  }

  pub fn depth(&self) -> Result<u32, Never> {
    fitted(self.held.len())
  }

  pub fn fits(&self, on: Input, held: &[&str], pressed: &str) -> Result<Fits, Never> {
    let Ok(played) = self.played();
    let Ok(press) = Identity::<(Played, Input, &str)>::SCHEMA.equivalent(
      &(played, self.on, self.pressed.as_str()),
      &(Played::ByAPress, on, pressed),
    );

    match press {
      Equivalence::Different => return Ok(Fits::No),
      Equivalence::Equal => {}
    }

    let held_words: BTreeSet<&str> = held.iter().copied().collect();

    for word in &self.held {
      match held_words.get(word.as_str()) {
        Some(_) => {}
        None => return Ok(Fits::No),
      }
    }

    Ok(Fits::Yes)
  }

  pub fn read(said: &str) -> Result<Self, Unbound> {
    Shortcut.decode(said)
  }

  fn makes_sense(&self) -> Result<(), Unbound> {
    match self.on {
      Input::Pad => self.on_the_pad(),
      Input::Keyboard => self.on_the_keyboard().map(|_chord| ()),
    }
  }

  fn pressed_button(&self) -> Result<(), Unbound> {
    let Ok(trigger) = vocabulary::is_trigger(&self.pressed);

    match trigger {
      Names::ATrigger => Err(Unbound::ATrigger(self.pressed.clone(), self.to_string())),
      Names::AButton => {
        vocabulary::button_name(&self.pressed)
          .map_err(|_unnamed| Unbound::NotOnThisMachine(self.pressed.clone()))?;

        Ok(())
      }
    }
  }

  fn held_button(&self, word: &str) -> Result<(), Unbound> {
    let Ok(trigger) = vocabulary::is_trigger(word);

    match trigger {
      Names::ATrigger => Ok(()),
      Names::AButton => {
        vocabulary::button_name(word)
          .map_err(|_unnamed| Unbound::NotOnThisMachine(word.to_owned()))?;

        Ok(())
      }
    }
  }

  fn on_the_pad(&self) -> Result<(), Unbound> {
    self.pressed_button()?;

    for word in &self.held {
      self.held_button(word)?;
    }

    Ok(())
  }

  fn pressed_key(&self) -> Result<KeyCode, Unbound> {
    let Ok(modifier) = keys::is_a_modifier(&self.pressed);

    match modifier {
      KeyKind::AModifier => Err(Unbound::AModifier(self.pressed.clone(), self.to_string())),
      KeyKind::AKey => keys::key_named(&self.pressed),
    }
  }

  fn on_the_keyboard(&self) -> Result<KeyboardChord<'_>, Unbound> {
    let code = self.pressed_key()?;
    let held = keys::modifier_mask(&self.held)?;
    Ok(KeyboardChord {
      code,
      held,
      words: &self.held,
    })
  }
}

#[doc = "A checked physical key and modifier mask. Keep the original words for compositor output."]
pub struct KeyboardChord<'a> {
  pub code: KeyCode,
  pub held: u64,
  words: &'a [String],
}

impl KeyboardChord<'_> {
  pub fn compositor(&self) -> Result<String, Unbound> {
    keys::bind_code(self.words, self.code)
  }
}

#[doc = "A single keyboard or gamepad chord. An empty string explicitly unbinds a job."]
pub struct Shortcut;

impl Shortcut {
  #[doc = "Select the bindings for one input in their original priority order."]
  pub fn for_input<'a>(
    &self,
    bindings: &'a [Binding],
    on: Input,
  ) -> Result<impl Iterator<Item = &'a Binding> + Clone + use<'a>, Never> {
    on.select(bindings, |binding| binding.on)
  }

  #[doc = "The controller's button report only constrains pad buttons. Triggers are axes."]
  pub fn available_on(&self, binding: &Binding, front: &Front) -> Result<Has, Never> {
    match binding.on {
      Input::Keyboard => return Ok(Has::Yes),
      Input::Pad => {}
    }

    for word in binding.held.iter().chain([&binding.pressed]) {
      let Ok(kind) = vocabulary::is_trigger(word);

      match kind {
        Names::ATrigger => continue,
        Names::AButton => {}
      }

      let button = match vocabulary::button_name(word) {
        Ok(button) => button,
        Err(_unrecognized) => return Ok(Has::No),
      };

      match front.can_send(button) {
        Ok(Has::Yes) => {}
        Ok(Has::No) => return Ok(Has::No),
      }
    }

    Ok(Has::Yes)
  }

  #[doc = "Project a keyboard binding to its physical key. Pad bindings have no keyboard action."]
  pub fn keyboard<'a>(&self, value: &'a Binding) -> Result<Option<KeyboardChord<'a>>, Unbound> {
    match value.on {
      Input::Keyboard => value.on_the_keyboard().map(Some),
      Input::Pad => Ok(None),
    }
  }
}

impl Schema for Shortcut {
  type Value = Binding;
  type Encoded = str;
  type Description = console_core_schema::Choices<Input>;
  type Requirements = ();
  type Error = Unbound;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(Input::SCHEMA)
  }

  fn check(&self, value: &Binding) -> Result<(), Unbound> {
    match (value.on, value.held.as_slice(), value.pressed.as_str()) {
      (Input::Pad, [], NOTHING) => Ok(()),
      _ => value.makes_sense(),
    }
  }

  fn read(&self, said: &str, _: &mut ()) -> Result<Binding, Unbound> {
    let text = said.trim();

    match text.len() {
      0 => {
        let Ok(nothing) = Binding::unbound();
        return Ok(nothing);
      }
      1.. => {}
    }

    parse_binding(text)
  }

  fn write(&self, value: &Binding, _: &mut ()) -> Result<String, Unbound> {
    Ok(value.to_string())
  }

  fn order_of_valid(&self, left: &Binding, right: &Binding) -> Result<Ordering, Never> {
    match (left.on, right.on) {
      (Input::Keyboard, Input::Keyboard) => {
        let Ok(left_mask) = keys::mask(&left.held);
        let Ok(right_mask) = keys::mask(&right.held);

        Ok(match (left_mask, right_mask) {
          (None, None) => left.cmp(right),
          (Some(_), _) | (None, Some(_)) => {
            (left_mask, &left.pressed).cmp(&(right_mask, &right.pressed))
          }
        })
      }
      (Input::Pad, _) | (Input::Keyboard, Input::Pad) => Ok(left.cmp(right)),
    }
  }

  fn equivalence_of_valid(&self, left: &Binding, right: &Binding) -> Result<Equivalence, Never> {
    self.equivalence_from_order(left, right)
  }
}

fn parse_binding(text: &str) -> Result<Binding, Unbound> {
  let (on, gesture) = input_and_gesture(text)?;
  let Ok((held, pressed)) = pressed_word(gesture);
  let binding = Binding { on, held, pressed };

  match gesture.len() {
    0 => binding.makes_sense()?,
    1.. => {}
  }

  Ok(binding)
}

fn input_and_gesture(said: &str) -> Result<(Input, &str), Unbound> {
  let (word, rest) = match said.split_once(':') {
    Some(parts) => parts,
    None => return Ok((Input::Pad, said)),
  };
  let input = Input::SCHEMA
    .decode(word.trim())
    .map_err(|_| Unbound::NoSuchInput(word.trim().to_owned(), said.to_owned()))?;
  Ok((input, rest.trim()))
}

fn pressed_word(gesture: &str) -> Result<(Vec<String>, String), Never> {
  let mut words: Vec<&str> = gesture.split('+').map(str::trim).collect();
  let pressed = match words.pop() {
    Some(pressed) => pressed.to_string(),
    None => String::new(),
  };
  let held = words.iter().map(|word| (*word).to_string()).collect();

  Ok((held, pressed))
}

impl fmt::Display for Binding {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let Ok(played) = self.played();

    match played {
      Played::ByNothing => return write!(out, "{NOTHING}"),
      Played::ByAPress => {}
    }

    let Ok(word) = self.on.word();
    let mut said: Vec<&str> = self.held.iter().map(String::as_str).collect();

    said.push(&self.pressed);

    write!(out, "{word}: {}", said.join(" + "))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  #[test]
  fn defaults_and_edits_preserve_the_same_input_priority() {
    let defaults = [
      (Input::Pad, "b"),
      (Input::Keyboard, "space"),
      (Input::Pad, "a"),
    ];
    let edits = defaults.map(|(on, button)| {
      let Ok(binding) = Binding::chord(on, &[], button);
      binding
    });
    let Ok(selected) = Input::Pad.select(&defaults, |entry| entry.0);
    let Ok(applied) = Shortcut.for_input(&edits, Input::Pad);
    assert_eq!(selected.map(|row| row.1).collect::<Vec<_>>(), ["b", "a"]);
    assert_eq!(
      applied
        .map(|binding| binding.pressed.as_str())
        .collect::<Vec<_>>(),
      ["b", "a"]
    );
  }

  #[test]
  fn a_binding_is_read_the_way_it_is_written() -> Result<(), Box<dyn Error>> {
    let held = Binding::read("l2 + right-paddle-bottom")?;

    assert_eq!(held.on, Input::Pad);
    assert_eq!(held.held, vec!["l2".to_string()]);
    assert_eq!(held.pressed, "right-paddle-bottom");
    assert_eq!(held.to_string(), "pad: l2 + right-paddle-bottom");

    Ok(())
  }

  #[test]
  fn a_button_on_its_own_holds_nothing() -> Result<(), Box<dyn Error>> {
    let alone = Binding::read("a")?;

    assert_eq!(alone.depth(), Ok(0));
    assert_eq!(alone.to_string(), "pad: a");

    Ok(())
  }

  #[test]
  fn a_paddle_can_be_held_the_way_a_trigger_can() -> Result<(), Box<dyn Error>> {
    let chord = Binding::read("left-paddle-top + right-paddle-top")?;

    assert_eq!(chord.held, vec!["left-paddle-top".to_string()]);
    assert_eq!(chord.depth(), Ok(1));

    Ok(())
  }

  #[test]
  fn projecting_a_chord_checks_the_key_and_modifiers_once() -> Result<(), Box<dyn Error>> {
    let binding = Binding::read("keyboard: super + ctrl + i")?;
    let physical = Shortcut.keyboard(&binding)?;
    let key = physical.ok_or("missing keyboard chord")?;
    assert_eq!(key.code, KeyCode::KEY_I);
    assert_eq!(key.held, 68);
    let text = key.compositor()?;
    assert_eq!(text, "SUPER+CTRL+code:31");
    let Ok(invalid) = Binding::chord(Input::Keyboard, &["i"], "k");
    assert!(matches!(Shortcut.keyboard(&invalid), Err(Unbound::AKey(_))));
    let Ok(pad) = Binding::pad("a");
    let unsupported = Shortcut.keyboard(&pad)?;
    assert!(unsupported.is_none());
    Ok(())
  }

  #[test]
  fn a_keyboard_binding_says_which_input_it_is_on() -> Result<(), Box<dyn Error>> {
    let chord = Binding::read("keyboard: super + i")?;

    assert_eq!(chord.on, Input::Keyboard);
    assert_eq!(chord.pressed, "i");
    assert_eq!(chord.to_string(), "keyboard: super + i");

    Ok(())
  }

  #[test]
  fn a_job_with_nothing_on_it_says_so_rather_than_being_left_out() -> Result<(), Box<dyn Error>> {
    let none = Binding::read("")?;

    assert_eq!(none.played(), Ok(Played::ByNothing));
    assert_eq!(none.to_string(), NOTHING);

    Ok(())
  }

  #[test]
  fn what_this_machine_cannot_press_is_a_fault_and_not_a_guess() {
    let trigger = Binding::read("l2 + r2").expect_err("r2 is what is held");

    assert!(matches!(trigger, Unbound::ATrigger(_, _)), "{trigger}");

    let nothing = Binding::read("triangle").expect_err("no such button");

    assert!(
      matches!(nothing, Unbound::NotOnThisMachine(ref said) if said == "triangle"),
      "{nothing}"
    );

    let key = Binding::read("keyboard: i + super").expect_err("super is held");

    assert!(matches!(key, Unbound::AModifier(_, _)), "{key}");

    let word = Binding::read("mouse: left").expect_err("no such input");

    assert!(
      matches!(word, Unbound::NoSuchInput(ref said, _) if said == "mouse"),
      "{word}"
    );
  }

  #[test]
  fn a_pad_button_is_not_a_key_and_a_key_is_not_a_pad_button() {
    let paddle = Binding::read("keyboard: left-paddle-top");
    let key = Binding::read("pad: super + i");

    assert!(
      matches!(paddle, Err(Unbound::NoSuchKey(ref said)) if said == "left-paddle-top"),
      "{paddle:?}"
    );
    assert!(
      matches!(key, Err(Unbound::NotOnThisMachine(ref said)) if said == "i"),
      "{key:?}"
    );
  }

  #[test]
  fn a_chord_fits_only_while_what_it_holds_is_held() -> Result<(), Box<dyn Error>> {
    let chord = Binding::read("l2 + dpad-up")?;

    assert_eq!(chord.fits(Input::Pad, &["l2"], "dpad-up"), Ok(Fits::Yes));
    assert_eq!(chord.fits(Input::Pad, &[], "dpad-up"), Ok(Fits::No));
    assert_eq!(
      chord.fits(Input::Keyboard, &["l2"], "dpad-up"),
      Ok(Fits::No)
    );

    Ok(())
  }

  #[test]
  fn something_else_held_does_not_stop_a_press_that_asks_for_nothing()
  -> Result<(), Box<dyn Error>> {
    let bare = Binding::read("left-paddle-top")?;

    assert_eq!(
      bare.fits(Input::Pad, &["l2", "r2"], "left-paddle-top"),
      Ok(Fits::Yes)
    );

    Ok(())
  }

  #[test]
  fn a_job_on_no_button_fits_nothing() {
    let Ok(none) = Binding::unbound();

    assert_eq!(none.fits(Input::Pad, &[], ""), Ok(Fits::No));
  }
}
