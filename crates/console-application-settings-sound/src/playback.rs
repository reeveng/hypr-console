//! Settings for processing the mixed playback before it reaches the output.
//! A leading JSON space keeps a negative gain from becoming a wpctl option.

use std::cmp::Ordering;
use std::num::NonZeroU32;

use console_core_controls::{Slider, Switch};
use console_core_external_programs::{LocalPrograms, Program};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_panel_user_interface::before::{LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{Aside, Handler, Row};
use console_panel_user_interface::running::run_output;

use crate::page::{PlaybackSetting, save_playback_setting, set_playback_switch};
use crate::rows::playback_switch;
use crate::sound::automatic_leveling;

const OUTPUT_LEVELING: &str = "console.balanced-playback.output-leveling";
const MIN_GAIN: i32 = -6;
const MAX_GAIN: i32 = 6;
const STEPS: NonZeroU32 = match NonZeroU32::new(MAX_GAIN.saturating_sub(MIN_GAIN).unsigned_abs())
{
  Some(steps) => steps,
  None => NonZeroU32::MIN,
};

#[derive(Clone, Copy)]
struct Band {
  label: &'static str,
  setting: &'static str,
}

const BANDS: [Band; 3] = [
  Band {
    label: "Bass",
    setting: "console.balanced-playback.bass",
  },
  Band {
    label: "Midrange",
    setting: "console.balanced-playback.mid",
  },
  Band {
    label: "Treble",
    setting: "console.balanced-playback.treble",
  },
];

#[derive(Clone, Copy)]
pub(super) enum Reading {
  Fresh,
  Cached,
}

impl Reading {
  fn setting(self, key: &str) -> Result<String, Never> {
    match self {
      Self::Fresh => {
        LocalObservations::run(run_and_note(key, Program::Wpctl, &["settings", key]))
      }
      Self::Cached => LocalObservations::run(last(key)),
    }
  }
}

fn change_output_leveling(next: Switch) -> Result<(), Never> {
  LocalPrograms::run(set_playback_switch(OUTPUT_LEVELING, next))
}

fn gain(report: &str) -> Result<Option<i32>, Never> {
  let present = match report
    .strip_prefix("Value: ")
    .and_then(|value| value.split_whitespace().next())
  {
    Some(value) => value,
    None => return Ok(None),
  };

  let value = match present.parse::<i32>() {
    Ok(value) => value,
    Err(fault) => {
      console_core_logging::warn!("could not read equalizer gain {present:?}: {fault}");
      return Ok(None);
    }
  };

  Ok((MIN_GAIN..=MAX_GAIN).contains(&value).then_some(value))
}

impl Band {
  fn set(self, value: i32) -> Result<(), Never> {
    let numeric_json = format!(" {value}");
    LocalPrograms::run(save_playback_setting(PlaybackSetting {
      setting: self.setting,
      value: &numeric_json,
    }))
  }

  fn row(self, value: i32) -> Result<Row, Never> {
    let said = match value.cmp(&0) {
      Ordering::Equal => String::from("0 dB"),
      Ordering::Less | Ordering::Greater => format!("{value:+} dB"),
    };
    let Ok(at) = fitted::<i32, u32>(value.saturating_sub(MIN_GAIN));
    let Ok(slider) = Slider::new(at, STEPS);
    let Ok(row) = Row::text(self.label, Aside(&said));
    let Ok(adjustable) = row.adjusting(move |step| {
      let Ok(report) = console_panel_user_interface::running::background(run_output(
        Program::Wpctl,
        &["settings", self.setting],
      ));
      let Ok(current) = gain(&report);

      match current {
        Some(now) => {
          let Ok(()) = self.set(now.saturating_add(step).clamp(MIN_GAIN, MAX_GAIN));
        }
        None => {}
      }
    });

    adjustable.sliding(slider)
  }
}

pub(super) fn rows(reading: Reading) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let Ok(report) = reading.setting(OUTPUT_LEVELING);
  let Ok(leveling) = automatic_leveling(&report);

  match leveling {
    Some(now) => {
      let Ok(row) = playback_switch("Output Leveling", now, change_output_leveling);
      rows.push(row);
    }
    None => {}
  }

  let mut equalizer = Equalizer::Flat;

  for band in BANDS {
    let Ok(band_reading) = reading.setting(band.setting);
    let Ok(current) = gain(&band_reading);

    match current {
      Some(value) => {
        match value {
          0 => {}
          ..=-1 | 1.. => equalizer = Equalizer::Adjusted,
        }

        let Ok(row) = band.row(value);
        rows.push(row);
      }
      None => {}
    }
  }

  match equalizer {
    Equalizer::Adjusted => {
      let Ok(reset) = Handler::and_stay(|showing| {
        for band in BANDS {
          let Ok(()) = band.set(0);
        }

        showing.refresh();
      });
      let Ok(row) = Row::new("Reset Equalizer", Aside("0 dB"), reset);
      rows.push(row);
    }
    Equalizer::Flat => {}
  }

  Ok(rows)
}

enum Equalizer {
  Flat,
  Adjusted,
}
