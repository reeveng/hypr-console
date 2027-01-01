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

use std::ffi::OsStr;
use std::io;

use console_core_arguments::Subcommand;
use console_device_external_programs::ExternalCommand as _;
pub use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Effect, Program, Programs};
use console_core_never::Never;
use console_core_words::Words;
pub use console_media_sound_effects::preview::LocalPreview;

pub use crate::preview::preview;
use crate::sound::volume_argument_from;
use console_application_settings_controls::level::{Muted, STEP, Step, apply_step, slider};
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_number_conversion::fitted;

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

/// pactl reports raw channel volumes alongside rounded percentages. Use the
/// slider position to choose a target, but scale the channels from their actual
/// peak so a fractional error cannot accumulate across successive presses.
#[derive(Clone, Copy, Default)]
pub struct Reading {
  percent: i32,
  peak: f64,
}

impl Reading {
  pub fn read(said: &str) -> Result<Option<Self>, Never> {
    let Ok(shown) = level(said);
    let Ok(number) = value(shown);
    let percent = match number.map(i32::try_from) {
      Some(Ok(level)) => level,
      Some(Err(_)) | None => return Ok(None),
    };

    /// PulseAudio's raw channel volume at 100%.
    const NORMAL: f64 = 65_536.0;
    let raw = said
      .split(',')
      .flat_map(|channel| {
        let (before, _) = channel.split_once('/')?;
        let token = before.split_whitespace().next_back()?;
        match token.parse::<u32>() {
          Ok(units) => Some(units),
          Err(_missing_units) => None,
        }
      })
      .max();
    let peak = match raw {
      Some(units) => f64::from(units) * 100.0 / NORMAL,
      None => f64::from(percent),
    };
    Ok(Some(Self { percent, peak }))
  }

  fn target(self, step: Step) -> Result<i32, Never> {
    let Ok(control) = slider(self.percent);
    let Ok(position) = control.at();
    let Ok(mark) = fitted::<u32, i32>(position);
    apply_step(mark.within_limits_multiply(STEP), step)
  }
}

pub fn asks(
  press: ButtonPress,
  device: &str,
  current: Reading,
) -> Result<Vec<Vec<String>>, Never> {
  match press {
    ButtonPress::Mute => mute_words(&["set-sink-mute", device, "toggle"]),
    ButtonPress::MicMute => mute_words(&["set-source-mute", device, "toggle"]),
    ButtonPress::Up => {
      let Ok(mut requests) = stepped_volume(device, current, Step(1));
      let Ok(unmute) = command_words(&["set-sink-mute", device, "0"]);
      requests.push(unmute);

      Ok(requests)
    }
    ButtonPress::Down => stepped_volume(device, current, Step(-1)),
  }
}

fn mute_words(arguments: &[&str]) -> Result<Vec<Vec<String>>, Never> {
  let Ok(words) = command_words(arguments);

  Ok(vec![words])
}

fn command_words(arguments: &[&str]) -> Result<Vec<String>, Never> {
  Ok(arguments.iter().map(|word| (*word).to_string()).collect())
}

fn stepped_volume(device: &str, current: Reading, step: Step) -> Result<Vec<Vec<String>>, Never> {
  let Ok(to) = current.target(step);

  match to.cmp(&current.percent) {
    std::cmp::Ordering::Equal => return Ok(Vec::new()),
    std::cmp::Ordering::Greater | std::cmp::Ordering::Less => {}
  }

  let Ok(volume) = volume_argument_from(current.peak, to);
  let Ok(words) = command_words(&["set-sink-volume", device, &volume]);

  Ok(vec![words])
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
      .flat_map(|word| {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MuteReport {
  Live,
  Muted,
  Unknown,
}

impl MuteReport {
  pub fn read(said: &str) -> Result<Self, Never> {
    let reply = said.trim();

    Ok(match (reply, Muted::from(reply.ends_with("yes"))) {
      ("Mute: no", _) => Self::Live,
      (_, Muted::Yes) => Self::Muted,
      (_, Muted::No) => Self::Unknown,
    })
  }

  pub fn for_display(self) -> Result<Muted, Never> {
    Ok(match self {
      Self::Muted => Muted::Yes,
      Self::Live | Self::Unknown => Muted::No,
    })
  }
}

pub fn muted(said: &str) -> Result<Muted, Never> {
  let Ok(report) = MuteReport::read(said);

  report.for_display()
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

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;
  const SINK: &str = "output";

  fn whole(percent: i32) -> Reading {
    Reading {
      percent,
      peak: f64::from(percent),
    }
  }

  #[test]
  fn rocker_steps_from_the_same_mark_as_the_slider() {
    for percent in [43, 44, 45, 46, 47] {
      assert_eq!(whole(percent).target(Step(1)), Ok(50));
      assert_eq!(whole(percent).target(Step(-1)), Ok(40));
    }
    for percent in (5..=95).step_by(5) {
      assert_eq!(whole(percent).target(Step(1)), apply_step(percent, Step(1)));
      assert_eq!(
        whole(percent).target(Step(-1)),
        apply_step(percent, Step(-1))
      );
    }
  }

  #[test]
  fn a_relative_change_uses_the_raw_peak_and_keeps_channel_balance() -> Result<(), Failure> {
    let report = "Volume: left: 8192 / 13% / -54 dB, right: 16383 / 25% / -36 dB";
    let Ok(reading) = Reading::read(report);
    let current = reading.ok_or("missing channels")?;
    let Ok(commands) = asks(ButtonPress::Up, SINK, current);
    let gain = commands
      .first()
      .and_then(|command| command.last())
      .ok_or("missing gain")?;
    let db = gain
      .strip_suffix("dB")
      .ok_or("expected a relative gain")?
      .parse::<f64>()?;
    let peak = 16383.0 * 100.0 / 65536.0 * 10_f64.powf(db / 60.0);
    assert!((peak - 30.0).abs() < 0.00001);
    Ok(())
  }

  #[test]
  fn turning_it_up_sets_the_level_before_unmuting() -> Result<(), Failure> {
    let Ok(asked) = asks(ButtonPress::Up, SINK, whole(50));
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
    let Ok(asked) = asks(ButtonPress::Down, SINK, whole(50));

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
      asks(ButtonPress::Mute, SINK, whole(50)),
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
      asks(ButtonPress::MicMute, source, whole(0)),
      Ok(vec![vec![
        "set-source-mute".to_string(),
        source.to_string(),
        "toggle".to_string(),
      ]])
    );
  }

  #[test]
  fn the_rocker_uses_the_same_volume_range_as_the_slider() {
    let Ok(above) = asks(ButtonPress::Up, SINK, whole(100));
    let Ok(below) = asks(ButtonPress::Down, SINK, whole(0));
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
    assert_eq!(muted("yes\n"), Ok(Muted::Yes));
    assert_eq!(muted("Mute: no"), Ok(Muted::No));
    assert_eq!(muted(""), Ok(Muted::No));
    assert_eq!(MuteReport::read(""), Ok(MuteReport::Unknown));
    assert_eq!(MuteReport::read("Mute: no"), Ok(MuteReport::Live));
  }
}
