//! Settings for processing the mixed playback before it reaches the output.

use crate::preferences::{FLAT, GAIN, Leveling};
use crate::{Band, Sound, rows::playback_switch};
use console_application_settings_controls::Reading;
use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_controls::Slider;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_panel_user_interface::page::{Aside, Handler, Row};
use std::cmp::Ordering;
use std::num::NonZeroU32;

const MIN_GAIN: i32 = *GAIN.0.start();
const MAX_GAIN: i32 = *GAIN.0.end();
const STEPS: NonZeroU32 = match NonZeroU32::new(
  {
    let Ok(value) = WithinLimits(MAX_GAIN).subtract(MIN_GAIN);
    value
  }
  .unsigned_abs(),
) {
  Some(steps) => steps,
  None => NonZeroU32::MIN,
};

impl Band {
  fn row<P: Sound>(self, value: i32) -> Result<Row, Never> {
    let Ok(label) = self.label();
    let Ok(said) = gain_label(value);
    let Ok(at) = fitted::<i32, u32>(value.within_limits_subtract(MIN_GAIN));
    let Ok(slider) = Slider::new(at, STEPS);
    let Ok(row) = Row::text(label, Aside(&said));
    let Ok(adjustable) = row.adjusting(move |step| {
      let Ok(()) = adjust_band::<P>(self, step);
    });

    adjustable.sliding(slider)
  }
}

fn gain_label(value: i32) -> Result<String, Never> {
  Ok(match value.cmp(&FLAT) {
    Ordering::Equal => format!("{value} dB"),
    Ordering::Less | Ordering::Greater => format!("{value:+} dB"),
  })
}

fn adjust_band<P: Sound>(band: Band, step: i32) -> Result<(), Never> {
  let Ok(current) = P::gain(Reading::Fresh, band);

  match current {
    Some(now) => {
      let Ok(()) = P::set_gain(band, now.within_limits_add(step).clamp(MIN_GAIN, MAX_GAIN));
    }
    None => {}
  }

  Ok(())
}

pub(super) fn rows<P: Sound>(reading: Reading) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();
  let Ok(leveling) = P::output_leveling(reading);
  let Ok(()) = push_output_leveling::<P>(&mut rows, leveling);
  let equalizer = equalizer_rows::<P>(&mut rows, reading)?;
  let Ok(()) = push_reset::<P>(&mut rows, equalizer);

  Ok(rows)
}

fn push_output_leveling<P: Sound>(
  rows: &mut Vec<Row>,
  leveling: Option<console_core_controls::Switch>,
) -> Result<(), Never> {
  match leveling {
    Some(now) => {
      let Ok(label) = Leveling::Output.label();
      let Ok(row) = playback_switch(label, now, P::set_output_leveling);
      rows.push(row);
    }
    None => {}
  }

  Ok(())
}

fn equalizer_rows<P: Sound>(rows: &mut Vec<Row>, reading: Reading) -> Result<Equalizer, Never> {
  let mut equalizer = Equalizer::Flat;

  for &band in Band::VARIANTS {
    let Ok(next) = note_band::<P>(rows, reading, band, equalizer);
    equalizer = next;
  }

  Ok(equalizer)
}

fn note_band<P: Sound>(
  rows: &mut Vec<Row>,
  reading: Reading,
  band: Band,
  equalizer: Equalizer,
) -> Result<Equalizer, Never> {
  let Ok(current) = P::gain(reading, band);

  match current {
    Some(value) => {
      let Ok(row) = band.row::<P>(value);
      rows.push(row);
      marked(equalizer, value)
    }
    None => Ok(equalizer),
  }
}

fn marked(equalizer: Equalizer, value: i32) -> Result<Equalizer, Never> {
  Ok(match value.cmp(&FLAT) {
    Ordering::Equal => equalizer,
    Ordering::Less | Ordering::Greater => Equalizer::Adjusted,
  })
}

fn push_reset<P: Sound>(rows: &mut Vec<Row>, equalizer: Equalizer) -> Result<(), Never> {
  match equalizer {
    Equalizer::Adjusted => {
      let Ok(reset) = Handler::and_stay(|showing| {
        let Ok(()) = clear_gains::<P>();

        showing.refresh();
      });
      let Ok(label) = gain_label(FLAT);
      let Ok(row) = Row::new("Reset Equalizer", Aside(&label), reset);
      rows.push(row);
    }
    Equalizer::Flat => {}
  }

  Ok(())
}

fn clear_gains<P: Sound>() -> Result<(), Never> {
  for &band in Band::VARIANTS {
    let Ok(()) = P::set_gain(band, FLAT);
  }

  Ok(())
}

enum Equalizer {
  Flat,
  Adjusted,
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_application_settings_controls::Linux;
  use console_panel_user_interface::page::Control;

  #[test]
  fn each_band_centers_on_its_default_and_reaches_both_limits() {
    for &band in Band::VARIANTS {
      let Ok(label) = band.label();
      let Ok(setting) = band.preference();
      for (gain, position, aside) in [
        (-6, 0, "-6 dB"),
        (setting.default, 6, "0 dB"),
        (6, 12, "+6 dB"),
      ] {
        let Ok(row) = band.row::<Linux>(gain);
        let Ok(slider) = Slider::new(position, STEPS);
        assert_eq!(row.says, label);
        assert_eq!(row.aside, aside);
        assert_eq!(row.control, Some(Control::Slider(slider)));
      }
    }
  }
}
