//! How a subscription and a word are spelled on the socket.
//!
//! Lines, because every source this relays is already lines and because a
//! person debugging a desktop should be able to hold `socat` against the
//! socket and read what is going past. These are the version-zero messages.
//! Versioned requests and snapshots also use the newline as their delimiter.
//!
//! An event group is one token, which is what makes `publish <event group> <the
//! line>` unambiguous. Paths are escaped. A defaults key is a single bounded
//! identifier, so settings cannot insert spaces or additional frames.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

use alloc::format;
use alloc::string::{String, ToString};
#[cfg(feature = "std")]
use std::path::PathBuf;

use console_core_never::Never;
mod groups;
pub use groups::{Change, EventGroup};

const NOTHING_AFTER_IT: &str = "";

pub const REPLY_BYTES: u32 = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
  Subscribe(EventGroup),
  Unsubscribe(EventGroup),
  Publish(Change),
}

pub fn encoded(message: &Message) -> Result<String, Never> {
  Ok(match message {
    Message::Subscribe(event_group) => {
      let Ok(token) = token(event_group);

      format!("subscribe {token}")
    }
    Message::Unsubscribe(event_group) => {
      let Ok(token) = token(event_group);

      format!("unsubscribe {token}")
    }
    Message::Publish(change) => {
      let Ok(token) = token(&change.event_group);

      format!("publish {token} {}", change.text)
    }
  })
}

pub fn decoded(line: &str) -> Result<Option<Message>, Never> {
  let (verb, rest) = match line.split_once(' ') {
    Some((verb, rest)) => (verb, rest),
    None => return Ok(None),
  };

  match verb {
    "subscribe" => event_group(rest).map(|group| group.map(Message::Subscribe)),
    "unsubscribe" => event_group(rest).map(|group| group.map(Message::Unsubscribe)),
    "publish" => {
      let Ok((spelled, text)) = decoded_spelled(rest);
      let Ok(group) = event_group(spelled);
      Ok(group.map(|event_group| {
        Message::Publish(Change {
          event_group,
          text: text.to_string(),
        })
      }))
    }
    _ => Ok(None),
  }
}

fn decoded_spelled(rest: &str) -> Result<(&str, &str), Never> {
  Ok(match rest.split_once(' ') {
    Some(both) => both,
    None => (rest, NOTHING_AFTER_IT),
  })
}

const COMPOSITOR: &str = "compositor";
const SOUND: &str = "sound";
const NETWORK: &str = "network";
const WIFI: &str = "wifi";
const BLUETOOTH: &str = "bluetooth";
const BATTERY: &str = "battery";
const NOTIFICATIONS: &str = "notifications";
const UNITS: &str = "units";
const PLAYER: &str = "player";
const KEYBOARD_SHORTCUTS: &str = "keyboard-shortcuts";

pub fn token(event_group: &EventGroup) -> Result<String, Never> {
  Ok(match event_group {
    EventGroup::Compositor => COMPOSITOR.to_string(),
    EventGroup::Sound => SOUND.to_string(),
    EventGroup::Network => NETWORK.to_string(),
    EventGroup::Wifi => WIFI.to_string(),
    EventGroup::Bluetooth => BLUETOOTH.to_string(),
    EventGroup::Battery => BATTERY.to_string(),
    EventGroup::Notifications => NOTIFICATIONS.to_string(),
    EventGroup::Units => UNITS.to_string(),
    EventGroup::Player => PLAYER.to_string(),
    EventGroup::KeyboardShortcuts => KEYBOARD_SHORTCUTS.to_string(),
    EventGroup::Default(key) => {
      let Ok(valid) = default_key(key);

      match valid {
        Some(name) => format!("default:{name}"),
        None => "default:".to_string(),
      }
    }
    #[cfg(feature = "std")]
    EventGroup::Path(at) => {
      let Ok(escaped) = escaped(&at.display().to_string());

      format!("path:{escaped}")
    }
  })
}

fn default_key(name: &str) -> Result<Option<&str>, Never> {
  match name.len() {
    1..=128 => Ok(name.bytes().try_fold(name, |key, byte| match byte {
      b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => Some(key),
      _ => None,
    })),
    _ => Ok(None),
  }
}

pub fn event_group(token: &str) -> Result<Option<EventGroup>, Never> {
  match token.strip_prefix("default:") {
    Some(name) => {
      let Ok(valid) = default_key(name);
      return Ok(valid.map(|key| EventGroup::Default(key.to_string())));
    }
    None => {}
  }

  #[cfg(feature = "std")]
  match token.strip_prefix("path:") {
    Some(at) => {
      let Ok(unescaped) = plain(at);
      return Ok(Some(EventGroup::Path(PathBuf::from(unescaped))));
    }
    None => {}
  }

  Ok(match token {
    COMPOSITOR => Some(EventGroup::Compositor),
    SOUND => Some(EventGroup::Sound),
    NETWORK => Some(EventGroup::Network),
    WIFI => Some(EventGroup::Wifi),
    BLUETOOTH => Some(EventGroup::Bluetooth),
    BATTERY => Some(EventGroup::Battery),
    NOTIFICATIONS => Some(EventGroup::Notifications),
    UNITS => Some(EventGroup::Units),
    PLAYER => Some(EventGroup::Player),
    KEYBOARD_SHORTCUTS => Some(EventGroup::KeyboardShortcuts),
    _ => None,
  })
}

#[cfg(feature = "std")]
fn escaped(at: &str) -> Result<String, Never> {
  Ok(at.replace('\\', "\\\\").replace(' ', "\\s"))
}

#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
  Backslash,
  None,
}

#[cfg(feature = "std")]
fn plain(at: &str) -> Result<String, Never> {
  let Ok((mut plain, pending)) = plain_pending(at);

  match pending {
    Pending::Backslash => plain.push('\\'),
    Pending::None => {}
  }

  Ok(plain)
}

#[cfg(feature = "std")]
fn plain_pending(at: &str) -> Result<(String, Pending), Never> {
  Ok(at.chars().fold(
    (String::new(), Pending::None),
    |(mut plain, pending), letter| {
      match (pending, letter) {
        (Pending::Backslash, 's') => plain.push(' '),
        (Pending::Backslash, '\\') => plain.push('\\'),
        (Pending::Backslash, other) => {
          plain.push('\\');
          plain.push(other);
        }
        (Pending::None, '\\') => return (plain, Pending::Backslash),
        (Pending::None, other) => plain.push(other),
      }

      (plain, Pending::None)
    },
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn round(message: &Message) -> Result<Option<Message>, Never> {
    let Ok(spelled) = encoded(message);

    decoded(&spelled)
  }

  #[test]
  fn default_keys_accept_only_one_to_128_ascii_identifier_bytes() {
    let longest = "A0-_".repeat(32);
    assert_eq!(default_key(&longest), Ok(Some(longest.as_str())));
    assert_eq!(default_key(&format!("{longest}a")), Ok(None));
    assert_eq!(default_key("."), Ok(Some(".")));
    assert_eq!(default_key("aé"), Ok(None));
  }

  #[test]
  fn invalid_default_names_cannot_create_another_frame() {
    for name in ["", "a b", "a\npublish sound hello", "a/b"] {
      let message = Message::Subscribe(EventGroup::Default(name.to_string()));
      assert_eq!(round(&message), Ok(None));
    }
  }

  #[test]
  fn every_event_group_survives_the_journey() {
    for event_group in [
      EventGroup::Compositor,
      EventGroup::Sound,
      EventGroup::Network,
      EventGroup::Wifi,
      EventGroup::Bluetooth,
      EventGroup::Battery,
      EventGroup::Notifications,
      EventGroup::Units,
      EventGroup::Player,
      EventGroup::Default("pointer-speed".to_string()),
      EventGroup::KeyboardShortcuts,
    ] {
      assert_eq!(
        round(&Message::Subscribe(event_group.clone())),
        Ok(Some(Message::Subscribe(event_group)))
      );
    }
  }

  #[test]
  fn keyboard_shortcut_notifications_keep_the_wire_spelling() {
    let group = EventGroup::KeyboardShortcuts;
    let message = Message::Unsubscribe(group);
    assert_eq!(
      encoded(&message),
      Ok("unsubscribe keyboard-shortcuts".to_string())
    );
    assert_eq!(decoded("unsubscribe keyboard-shortcuts"), Ok(Some(message)));
    assert_eq!(decoded("subscribe keyboard-shortcuts extra"), Ok(None));
    let Ok(changed) = decoded("publish keyboard-shortcuts");
    assert_eq!(
      changed,
      Some(Message::Publish(Change {
        event_group: EventGroup::KeyboardShortcuts,
        text: String::new()
      }))
    );
  }

  #[cfg(feature = "std")]
  #[test]
  fn a_watched_path_with_a_space_in_it_comes_back_whole() {
    let at = PathBuf::from("/home/someone/My Pictures/a\\b");
    let message = Message::Subscribe(EventGroup::Path(at.clone()));

    assert_eq!(
      round(&message),
      Ok(Some(Message::Subscribe(EventGroup::Path(at))))
    );
  }

  #[test]
  fn what_a_source_said_is_passed_on_exactly() {
    let change = Change {
      event_group: EventGroup::Compositor,
      text: "openwindow>>a1b2,1,alacritty,a terminal".to_string(),
    };

    assert_eq!(
      round(&Message::Publish(change.clone())),
      Ok(Some(Message::Publish(change)))
    );
  }

  #[test]
  fn a_word_with_nothing_after_it_is_still_a_word() {
    let change = Change {
      event_group: EventGroup::Sound,
      text: String::new(),
    };

    assert_eq!(
      round(&Message::Publish(change.clone())),
      Ok(Some(Message::Publish(change)))
    );
  }

  #[test]
  fn nonsense_on_a_socket_anyone_can_open_is_refused_rather_than_guessed_at() {
    let Ok(nothing) = decoded("");
    let Ok(a_verb_alone) = decoded("subscribe");
    let Ok(an_unknown_event_group) = decoded("subscribe nothing-like-that");
    let Ok(an_unknown_verb) = decoded("shout compositor");

    assert_eq!(nothing, None);
    assert_eq!(a_verb_alone, None);
    assert_eq!(an_unknown_event_group, None);
    assert_eq!(an_unknown_verb, None);
  }
}
