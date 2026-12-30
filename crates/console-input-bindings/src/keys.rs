//! The keyboard's words, and the two other vocabularies they have to reach.
//!
//! A person says `super + i`. The kernel says `KEY_I` with `KEY_LEFTMETA`
//! held, which is what the card reading a press off a device is handed. The
//! compositor wants a bind, and that is the third: `SUPER+code:31`, joined
//! with a plus because the compositor is configured in lua and `hl.bind`
//! parses one key string rather than the legacy parser's comma. Its own
//! answer comes back a fourth way -- a number with a bit per modifier -- so
//! [`mask`] is the same list read the other way round, and neither is spelled
//! anywhere but here.
//!
//! `code:` rather than a keysym is the decision worth arguing. Hyprland will
//! take either, and a keysym is what the key *produces*, which is a function
//! of the layout the keyboard is wearing -- so a shortcut written as `I` stops
//! working the moment someone switches that keyboard to Greek, and stops
//! working differently on each layout. A code is the key itself, in the place
//! it is on the board, whatever it is currently printing. That is what a
//! person means by "Super and I": the key their finger is already on. The
//! number is the kernel's plus eight, which is X11's offset and the one piece
//! of arithmetic in this file.
//!
//! What is *not* here is what a key types. That is xkb's, and asking it is
//! `console_input_keyboard_service::keymap` -- a crate this one may not link, because
//! it is a port of wvkbd and carries wvkbd's license. Nothing here needs it:
//! a binding names a key, and naming a key is not the same question as what
//! comes out when it is pressed.

use console_core_arithmetic::WithinLimitsAdd;
use std::str::FromStr;

use console_core_never::Never;
use console_core_schema::{Effect, Identity, Schema, first_by_key};
use console_input_event_devices::KeyCode;

use crate::Unbound;

const X11: u16 = 8;

const PREFIX: &str = "KEY_";

const JOINED: &str = "+";

pub const MODIFIERS: [(&str, &str, u64, KeyCode, KeyCode); 4] = [
  (
    "super",
    "SUPER",
    64,
    KeyCode::KEY_LEFTMETA,
    KeyCode::KEY_RIGHTMETA,
  ),
  (
    "ctrl",
    "CTRL",
    4,
    KeyCode::KEY_LEFTCTRL,
    KeyCode::KEY_RIGHTCTRL,
  ),
  (
    "shift",
    "SHIFT",
    1,
    KeyCode::KEY_LEFTSHIFT,
    KeyCode::KEY_RIGHTSHIFT,
  ),
  ("alt", "ALT", 8, KeyCode::KEY_LEFTALT, KeyCode::KEY_RIGHTALT),
];

const NAMED: [&str; 43] = [
  "space",
  "enter",
  "tab",
  "escape",
  "backspace",
  "delete",
  "insert",
  "home",
  "end",
  "pageup",
  "pagedown",
  "up",
  "down",
  "left",
  "right",
  "minus",
  "equal",
  "leftbrace",
  "rightbrace",
  "semicolon",
  "apostrophe",
  "grave",
  "backslash",
  "comma",
  "period",
  "slash",
  "capslock",
  "print",
  "power",
  "mute",
  "mic-mute",
  "volume-up",
  "volume-down",
  "brightness-up",
  "brightness-down",
  "calculator",
  "display-switch",
  "performance",
  "selective-screenshot",
  "play-pause",
  "next-track",
  "previous-track",
  "touchpad-toggle",
];

const CALLED: [(&str, &str); 16] = [
  ("escape", "esc"),
  ("period", "dot"),
  ("return", "enter"),
  ("print", "sysrq"),
  ("mic-mute", "micmute"),
  ("volume-up", "volumeup"),
  ("volume-down", "volumedown"),
  ("brightness-up", "brightnessup"),
  ("brightness-down", "brightnessdown"),
  ("calculator", "calc"),
  ("display-switch", "switchvideomode"),
  ("selective-screenshot", "selective_screenshot"),
  ("play-pause", "playpause"),
  ("next-track", "nextsong"),
  ("previous-track", "previoussong"),
  ("touchpad-toggle", "touchpad_toggle"),
];

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyz";

const DIGITS: &str = "1234567890";

const FUNCTIONS: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
  AModifier,
  AKey,
}

pub fn every() -> Result<Vec<String>, Never> {
  let mut said: Vec<String> = LETTERS.chars().map(|letter| letter.to_string()).collect();

  said.extend(DIGITS.chars().map(|digit| digit.to_string()));
  said.extend((1..=FUNCTIONS).map(|which| format!("f{which}")));
  said.extend(NAMED.iter().map(|word| (*word).to_string()));

  Ok(said)
}

pub fn is_a_modifier(word: &str) -> Result<KeyKind, Never> {
  let Ok(modifier) = held_as(word);

  Ok(modifier.map_or(KeyKind::AKey, |_| KeyKind::AModifier))
}

pub fn modifier_of(code: KeyCode) -> Result<Option<&'static str>, Never> {
  Ok(MODIFIERS.iter().find_map(|(spoken, _, _, left, right)| {
    let Ok(found) = Identity::<KeyCode>::SCHEMA
      .first_by_key(&[*left, *right], &code, |key| key)
      .map(|pair| pair.map(|_| *spoken))
      .run(&mut ());
    found
  }))
}

pub fn held_as(word: &str) -> Result<Option<&'static str>, Never> {
  first_by_key(&MODIFIERS, word, |row| row.0)
    .map(|found| found.map(|row| row.1))
    .run(&mut ())
}

pub fn code(wanted: &str) -> Result<Option<KeyCode>, Never> {
  let Ok(every) = every();
  let Ok(found) = first_by_key(&every, wanted, String::as_str).run(&mut ());

  match found {
    Some(word) => known_code(word),
    None => Ok(None),
  }
}

fn known_code(word: &str) -> Result<Option<KeyCode>, Never> {
  let Ok(alias) = first_by_key(&CALLED, word, |row| row.0).run(&mut ());
  let tail = alias.map_or(word, |row| row.1);
  let named = format!("{PREFIX}{}", tail.to_uppercase());

  Ok(match KeyCode::from_str(&named) {
    Ok(code) => Some(code),
    Err(_unknown) => {
      console_core_logging::warn!(
        "console-input-bindings: {word:?} is a word this desktop uses and the kernel \
                 has no {named}, so nothing can be bound to it"
      );

      None
    }
  })
}

pub fn key_name(code: KeyCode) -> Result<Option<String>, Never> {
  let Ok(every) = every();

  Identity::<Option<KeyCode>>::SCHEMA
    .first_by_key(&every, &Some(code), |word| {
      let Ok(found) = known_code(word);
      found
    })
    .map(|found| found.cloned())
    .run(&mut ())
}

pub fn key_named(word: &str) -> Result<KeyCode, Unbound> {
  let Ok(found) = code(word);

  found.ok_or_else(|| Unbound::NoSuchKey(word.to_string()))
}

pub(crate) fn bind_code(held: &[String], code: KeyCode) -> Result<String, Unbound> {
  let mut words = Vec::with_capacity(held.len());

  for word in held {
    let Ok(hyprland) = held_as(word);
    let modifier = hyprland.ok_or_else(|| Unbound::AKey(word.clone()))?;
    words.push(modifier);
  }

  let Ok(text) = join_code(&words, code);
  Ok(text)
}

fn join_code(words: &[&str], code: KeyCode) -> Result<String, Never> {
  let mut said = words.join(JOINED);

  match said.len() {
    0 => {}
    1.. => said.push_str(JOINED),
  }

  Ok(format!("{said}code:{}", code.0.within_limits_add(X11)))
}

pub fn bind(held: &[String], pressed: &str) -> Result<Option<String>, Never> {
  let Ok(decoded) = code(pressed);

  let key = match decoded {
    Some(key) => key,
    None => return Ok(None),
  };
  Ok(match bind_code(held, key) {
    Ok(text) => Some(text),
    Err(_invalid_modifier) => None,
  })
}

pub fn mask(held: &[String]) -> Result<Option<u64>, Never> {
  Ok(match modifier_mask(held) {
    Ok(mask) => Some(mask),
    Err(_invalid_modifier) => None,
  })
}

pub(crate) fn modifier_mask(held: &[String]) -> Result<u64, Unbound> {
  let mut said: u64 = 0;

  for word in held {
    let Ok(found) = first_by_key(&MODIFIERS, word.as_str(), |row| row.0).run(&mut ());

    match found {
      Some((_, _, mask, _, _)) => said |= mask,
      None => return Err(Unbound::AKey(word.clone())),
    }
  }

  Ok(said)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  use std::error::Error;

  #[test]
  fn a_letter_is_the_key_of_that_name() {
    assert_eq!(code("i"), Ok(Some(KeyCode::KEY_I)));
    assert_eq!(code("f5"), Ok(Some(KeyCode::KEY_F5)));
    assert_eq!(code("space"), Ok(Some(KeyCode::KEY_SPACE)));
  }

  #[test]
  fn the_words_a_person_uses_are_not_always_the_kernels() {
    assert_eq!(code("escape"), Ok(Some(KeyCode::KEY_ESC)));
    assert_eq!(code("period"), Ok(Some(KeyCode::KEY_DOT)));
  }

  #[test]
  fn every_word_this_desktop_uses_is_a_key_the_kernel_has() {
    let Ok(every) = every();

    for word in &every {
      let Ok(found) = code(word);

      assert!(
        found.is_some(),
        "{word:?} is a word here and no key on any keyboard"
      );
    }
  }

  #[test]
  fn a_key_is_said_back_the_way_it_was_written() -> Result<(), Box<dyn Error>> {
    let Ok(every) = every();

    for word in every {
      let Ok(found) = code(&word);
      let code = found.ok_or_else(|| format!("{word} is offered and is no key"))?;

      assert_eq!(key_name(code), Ok(Some(word.clone())), "{word}");
    }

    Ok(())
  }

  #[test]
  fn what_is_held_is_a_number_the_compositor_says_back() {
    assert_eq!(mask(&[]), Ok(Some(0)));
    assert_eq!(mask(&["super".to_string()]), Ok(Some(64)));
    assert_eq!(
      mask(&["super".to_string(), "shift".to_string()]),
      mask(&["shift".to_string(), "super".to_string()]),
      "a mask is what is held and not the order it was written in"
    );
    assert_eq!(mask(&["nonesuch".to_string()]), Ok(None));
  }

  #[test]
  fn nothing_this_desktop_cannot_say_is_a_key() {
    assert_eq!(
      code("leftmeta"),
      Ok(None),
      "a modifier is held, not pressed"
    );
    assert_eq!(code("nonesuch"), Ok(None));
    assert!(
      matches!(key_named("nonesuch"), Err(Unbound::NoSuchKey(ref said)) if said == "nonesuch")
    );
  }

  #[test]
  fn a_modifier_is_held_and_the_compositor_has_its_own_word_for_it() {
    assert_eq!(is_a_modifier("super"), Ok(KeyKind::AModifier));
    assert_eq!(is_a_modifier("i"), Ok(KeyKind::AKey));
    assert_eq!(held_as("ctrl"), Ok(Some("CTRL")));
    assert_eq!(modifier_of(KeyCode::KEY_RIGHTSHIFT), Ok(Some("shift")));
  }

  #[test]
  fn a_bind_names_the_key_by_where_it_is_and_not_by_what_it_types() {
    let held = vec!["super".to_string()];

    assert_eq!(
      bind(&held, "i"),
      Ok(Some(format!(
        "SUPER+code:{}",
        KeyCode::KEY_I.0.within_limits_add(X11)
      )))
    );
  }

  #[test]
  fn a_key_on_its_own_is_a_bind_with_nothing_in_front_of_it() {
    assert_eq!(
      bind(&[], "f5"),
      Ok(Some(format!(
        "code:{}",
        KeyCode::KEY_F5.0.within_limits_add(X11)
      )))
    );
  }
}
