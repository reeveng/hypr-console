//! Settings for processing the mixed playback before it reaches the output.

use crate::{Band, Sound, rows::playback_switch};
use console_application_settings_controls::Reading;
use console_core_controls::Slider;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_panel_user_interface::page::{Aside, Handler, Row};
use std::cmp::Ordering;
use std::num::NonZeroU32;

pub(super) const MIN_GAIN: i32 = -6;
pub(super) const MAX_GAIN: i32 = 6;
const STEPS: NonZeroU32 = match NonZeroU32::new(MAX_GAIN.saturating_sub(MIN_GAIN).unsigned_abs())
{
  Some(steps) => steps,
  None => NonZeroU32::MIN,
};

const BANDS: [Band; 3] = [Band::Bass, Band::Midrange, Band::Treble];

impl Band {
  fn row<P: Sound>(self, value: i32) -> Result<Row, Never> {
    let label = match self {
      Self::Bass => "Bass",
      Self::Midrange => "Midrange",
      Self::Treble => "Treble",
    };
    let said = match value.cmp(&0) {
      Ordering::Equal => String::from("0 dB"),
      Ordering::Less | Ordering::Greater => format!("{value:+} dB"),
    };
    let Ok(at) = fitted::<i32, u32>(value.saturating_sub(MIN_GAIN));
    let Ok(slider) = Slider::new(at, STEPS);
    let Ok(row) = Row::text(label, Aside(&said));
    let Ok(adjustable) = row.adjusting(move |step| {
      let Ok(current) = P::gain(Reading::Fresh, self);

      match current {
        Some(now) => {
          let Ok(()) = P::set_gain(self, now.saturating_add(step).clamp(MIN_GAIN, MAX_GAIN));
        }
        None => {}
      }
    });

    adjustable.sliding(slider)
  }
}

pub(super) fn rows<P: Sound>(reading: Reading) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let Ok(leveling) = P::output_leveling(reading);

  match leveling {
    Some(now) => {
      let Ok(row) = playback_switch("Output Leveling", now, P::set_output_leveling);
      rows.push(row);
    }
    None => {}
  }

  let mut equalizer = Equalizer::Flat;

  for band in BANDS {
    let Ok(current) = P::gain(reading, band);

    match current {
      Some(value) => {
        match value {
          0 => {}
          ..=-1 | 1.. => equalizer = Equalizer::Adjusted,
        }

        let Ok(row) = band.row::<P>(value);
        rows.push(row);
      }
      None => {}
    }
  }

  match equalizer {
    Equalizer::Adjusted => {
      let Ok(reset) = Handler::and_stay(|showing| {
        for band in BANDS {
          let Ok(()) = P::set_gain(band, 0);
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
