//! The volume rocker on the top edge.
//!
//! Turning it up also unsilences, after the level has been set. Turning it
//! down leaves the current mute state in place.
//!
//! The other half is where the number went when it left the bar. The bar wears
//! a glyph and no percentage: three speaker marks say quiet, middling and loud,
//! which is what an icon is for. What the number was actually for is this
//! rocker -- pressing it and seeing the figure move is how anyone knows it did
//! anything -- so the figure is said at the moment it changes, where someone
//! is already looking.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::io;

use console_core_arguments::Subcommand;
pub use console_core_external_programs::LocalPrograms;
use console_core_external_programs::{Effect, Program, Programs};
use console_core_never::Never;
use console_core_words::Words;
use console_sound_effects::SoundEffects;
pub use console_sound_effects::preview::LocalPreview;
use console_sound_effects::preview::PreviewServices;

use crate::sound::{VolumeStep, volume_argument};
use console_application_settings_controls::level::{Muted, Step, apply_step};

const NOTHING_HEARD: &str = "?";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum ButtonPress {
  #[words(word = "up", about = "louder, and unsilenced")]
  Up,
  #[words(word = "down", about = "quieter")]
  Down,
  #[words(word = "mute", about = "silence it, or stop silencing it")]
  Mute,
  #[words(word = "mic-mute", about = "mute or unmute the default microphone")]
  MicMute,
}

impl Subcommand for ButtonPress {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(ButtonPress::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    ButtonPress::about(self)
  }
}

pub fn asks(press: ButtonPress, device: &str, current: i32) -> Result<Vec<Vec<String>>, Never> {
  let words = |arguments: &[&str]| arguments.iter().map(|word| (*word).to_string()).collect();
  let step = match press {
    ButtonPress::Up => Step(1),
    ButtonPress::Down => Step(-1),
    ButtonPress::Mute => return Ok(vec![words(&["set-sink-mute", device, "toggle"])]),
    ButtonPress::MicMute => return Ok(vec![words(&["set-source-mute", device, "toggle"])]),
  };

  let Ok(next) = apply_step(current, step);
  let mut requests = Vec::new();

  match next.cmp(&current) {
    Ordering::Less | Ordering::Greater => {
      let Ok(volume) = volume_argument(VolumeStep {
        from: current,
        to: next,
      });
      requests.push(words(&["set-sink-volume", device, &volume]));
    }
    Ordering::Equal => {}
  }

  match press {
    ButtonPress::Up => requests.push(words(&["set-sink-mute", device, "0"])),
    ButtonPress::Down | ButtonPress::Mute | ButtonPress::MicMute => {}
  }

  Ok(requests)
}

#[must_use = "this effect does nothing until it is run"]
pub fn sound_server<Dependency: Programs>(
  arguments: &[impl AsRef<OsStr>],
) -> impl Effect<String, io::Error, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(mut asking) = Program::Pactl.command();
    let said = programs.capture(asking.env("LC_ALL", "C").args(arguments))?;

    match said.status.code() {
      Some(0) => String::from_utf8(said.stdout).map_err(io::Error::other),
      Some(_) | None => {
        let diagnostic = String::from_utf8(said.stderr).map_err(io::Error::other)?;

        Err(io::Error::other(diagnostic))
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn preview<Dependency: PreviewServices>(
  sink: &str,
  muted: Muted,
  level: Option<i64>,
) -> impl Effect<(), Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(effects) = SoundEffects::current().run(services.settings());

    match (effects, muted, level, sink) {
      (SoundEffects::On, Muted::No, Some(1..), "") => {}
      (SoundEffects::On, Muted::No, Some(1..), output) => {
        match console_sound_effects::play_volume(output).run(services) {
          Ok(()) => {}
          Err(fault) => console_core_logging::warn!("could not play the volume preview: {fault}"),
        }
      }
      _silent => {}
    }

    Ok(())
  }
}

pub fn volume_label(level: Option<&str>, muted: Muted) -> Result<String, Never> {
  match muted {
    Muted::Yes => Ok("Silent".to_string()),
    Muted::No => Ok(format!(
      "Volume {}",
      match level {
        Some(level_2) => level_2,
        None => NOTHING_HEARD,
      }
    )),
  }
}

pub fn level(said: &str) -> Result<Option<&str>, Never> {
  Ok(
    said
      .split_whitespace()
      .filter_map(|word| {
        let percent = word.trim_end_matches(',');
        let checked_value = percent.strip_suffix('%')?;
        let number = match checked_value.parse::<u32>() {
          ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
          ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None,
        }?;

        Some((number, percent))
      })
      .max_by_key(|&(number, _)| number)
      .map(|(_, percent)| percent),
  )
}

pub fn muted(said: &str) -> Result<Muted, Never> {
  match SuffixMatch::from(said.trim().ends_with("yes")) {
    SuffixMatch::Found => Ok(Muted::Yes),
    SuffixMatch::NotFound => Ok(Muted::No),
  }
}

pub fn value(level: Option<&str>) -> Result<Option<i64>, Never> {
  let said = match level {
    Some(said) => said,
    None => return Ok(None),
  };

  let value = match said.trim_end_matches('%').parse::<i64>() {
    Ok(value) => value,
    Err(_not_a_number) => return Ok(None),
  };

  Ok(Some(value))
}

enum SuffixMatch {
  Found,
  NotFound,
}

impl ::core::convert::From<bool> for SuffixMatch {
  fn from(suffix_matches: bool) -> Self {
    match suffix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;
  const SINK: &str = "output";

  #[test]
  fn turning_it_up_sets_the_level_before_unmuting() -> Result<(), Failure> {
    let Ok(asked) = asks(ButtonPress::Up, SINK, 50);
    let raising = asked.first().ok_or("nothing asked")?;
    let unmuting = asked.get(1).ok_or("one thing asked")?;

    assert_eq!(raising.first().map(String::as_str), Some("set-sink-volume"));
    assert_eq!(raising.get(1).map(String::as_str), Some(SINK));
    assert_eq!(unmuting.first().map(String::as_str), Some("set-sink-mute"));
    assert_eq!(unmuting.get(1).map(String::as_str), Some(SINK));
    assert_eq!(unmuting.get(2).map(String::as_str), Some("0"));

    Ok(())
  }

  #[test]
  fn turning_it_down_leaves_it_silenced() {
    let Ok(asked) = asks(ButtonPress::Down, SINK, 50);

    assert_eq!(asked.len(), 1);
    assert!(!asked.iter().any(|arguments| {
      arguments
        .first()
        .is_some_and(|verb| verb == "set-sink-mute")
    }));
  }

  #[test]
  fn mute_is_a_toggle_and_moves_no_number() {
    assert_eq!(
      asks(ButtonPress::Mute, SINK, 50),
      Ok(vec![vec![
        "set-sink-mute".to_string(),
        SINK.to_string(),
        "toggle".to_string()
      ]])
    );
  }

  #[test]
  fn microphone_mute_toggles_only_the_capture_source() {
    let source = "microphone";

    assert_eq!(
      asks(ButtonPress::MicMute, source, 0),
      Ok(vec![vec![
        "set-source-mute".to_string(),
        source.to_string(),
        "toggle".to_string(),
      ]])
    );
  }

  #[test]
  fn the_rocker_uses_the_same_volume_range_as_the_slider() {
    let Ok(above) = asks(ButtonPress::Up, SINK, 100);
    let Ok(below) = asks(ButtonPress::Down, SINK, 0);
    assert_eq!(above.len(), 1);
    assert_eq!(
      above
        .first()
        .and_then(|request| request.first())
        .map(String::as_str),
      Some("set-sink-mute")
    );
    assert!(below.is_empty());
  }

  #[test]
  fn nothing_but_the_three_words_is_a_press() {
    assert_eq!(ButtonPress::from_word("up"), Ok(Some(ButtonPress::Up)));
    assert_eq!(ButtonPress::from_word("UP"), Ok(None));
    assert_eq!(ButtonPress::from_word(""), Ok(None));
  }

  #[test]
  fn the_percentage_is_read_out_of_what_pactl_says() {
    let said = "Volume: front-left: 32768 /  50% / -18.06 dB,   front-right: 32768 /  50%\n";
    let Ok(found) = level(said);

    assert_eq!(found, Some("50%"));
    assert_eq!(value(found), Ok(Some(50)));
  }

  #[test]
  fn the_preview_accounts_for_the_loudest_channel() {
    let said = "Volume: front-left: 0 / 0% / -inf dB, front-right: 32768 / 50% / -18.06 dB";
    assert_eq!(level(said), Ok(Some("50%")));
  }

  #[test]
  fn nothing_pactl_says_is_ever_a_reason_to_fail() {
    assert_eq!(level(""), Ok(None));
    assert_eq!(value(None), Ok(None));
    assert_eq!(volume_label(None, Muted::No), Ok("Volume ?".to_string()));
  }

  #[test]
  fn silence_is_said_rather_than_shown_as_a_number() {
    assert_eq!(
      volume_label(Some("50%"), Muted::Yes),
      Ok("Silent".to_string())
    );
    assert_eq!(
      volume_label(Some("50%"), Muted::No),
      Ok("Volume 50%".to_string())
    );
  }

  #[test]
  fn what_mute_says_is_read_off_the_end_of_the_line() {
    assert_eq!(muted("Mute: yes"), Ok(Muted::Yes));
    assert_eq!(muted("Mute: no"), Ok(Muted::No));
    assert_eq!(muted(""), Ok(Muted::No));
  }
}
