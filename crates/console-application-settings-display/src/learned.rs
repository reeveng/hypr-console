//! How bright she likes it in this much light, learned from the rocker.
//!
//! Nothing here ships a curve, and that is the whole argument. A table of lux
//! against brightness written in this repository would be one person's eyes on
//! one panel in one room, and every machine that ever ran it would inherit a
//! preference nobody on it had expressed. The sensor cannot be calibrated here
//! either: what the raw number means depends on the glass over it, and what a
//! comfortable screen is depends on who is looking.
//!
//! So it is taught instead. Every press of the brightness rocker is a person
//! saying what they want in the light they are sitting in, which is a reading
//! and a level and therefore a sample, and it costs them nothing to give
//! because they were pressing it anyway. Before the first press this knows
//! nothing and does nothing; the first thing it ever does is something it was
//! told.
//!
//! **A band and not a curve.** The light in a room runs over four decades from
//! a dark bedroom to direct sun, the eye reads it as a logarithm, and nobody
//! is going to press the rocker often enough to fit anything. So the ladder is
//! a band per half-decade of the sensor's own number, one level held in each,
//! and a band that has been taught twice keeps half of what it knew and half
//! of what it has just been told -- so a press made for some other reason
//! moves it rather than replacing it, and two presses agreeing carry it most
//! of the way.
//!
//! **Between taught bands it interpolates, outside them it holds.** Linear in
//! the band, which is logarithmic in the light, which is the shape the eye
//! reads by. A machine taught one band answers that level everywhere: wrong in
//! bright sun, and wrong in the direction of a screen somebody can still see.
//!
//! **Being wrong costs one press, and the press is the next sample.** That is
//! what makes the whole of this safe to run without asking. There is no state
//! it can get into that a person cannot correct in the way they were already
//! going to, and correcting it is how it stops being wrong.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_schema::{Codec, Schema, Unsigned};
pub use console_device_preferences::brightness::{FOLLOW, Following, following};
use console_operating_system_atomic_writes::{Effect, Reader, Stored, Unwritten, Writer};

use crate::light::Lit;
use crate::screen::{BRIGHTEST, DARKEST};

pub const NAMED: &str = "learned-brightness";

pub const EDGES: [i64; 10] = [1, 3, 10, 30, 100, 300, 1000, 3000, 10000, 30000];

pub const BANDS: u32 = 11;

pub const HALVES: i64 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Band(pub u32);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Levels {
  bands: [Option<i64>; 11],
}

pub fn band(lit: Lit) -> Result<Band, Never> {
  let Lit(raw) = lit;

  let Ok(under) = fitted(EDGES.iter().reject(|edge| **edge > raw).count());

  Ok(Band(under))
}

fn ladder(which: u32) -> Result<i64, Never> {
  fitted::<_, i64>(which)
}

fn interpolate(under: (u32, i64), over: (u32, i64), which: u32) -> Result<i64, Never> {
  let (low, at_low) = under;
  let (high, at_high) = over;

  let Ok(low_2) = ladder(low);
  let Ok(high_2) = ladder(high);
  let Ok(which_2) = ladder(which);

  let across = high_2.within_limits_subtract(low_2).max(1);
  let along = which_2.within_limits_subtract(low_2);
  let climb = at_high.within_limits_subtract(at_low);

  Ok(
    at_low.within_limits_add(
      climb
        .within_limits_multiply(along)
        .within_limits_divide(across),
    ),
  )
}

impl Levels {
  pub fn empty() -> Result<Self, Never> {
    Ok(Levels { bands: [None; 11] })
  }

  fn under(&self, which: u32) -> Result<Option<(u32, i64)>, Never> {
    let Ok(which_2) = index(which);

    Ok(
      self
        .bands
        .iter()
        .enumerate()
        .take(which_2)
        .flat_map(|(at, held)| held.map(|level| (at, level)))
        .next_back()
        .map(|(at, level)| {
          let Ok(at_2) = fitted(at);

          (at_2, level)
        }),
    )
  }

  fn over(&self, which: u32) -> Result<Option<(u32, i64)>, Never> {
    let Ok(which_2) = index(which);

    Ok(
      self
        .bands
        .iter()
        .enumerate()
        .skip(which_2.within_limits_add(1))
        .flat_map(|(at, held)| held.map(|level| (at, level)))
        .next()
        .map(|(at, level)| {
          let Ok(at_2) = fitted(at);

          (at_2, level)
        }),
    )
  }

  pub fn taught(&self, band: Band, level: i64) -> Result<Self, Never> {
    let Band(which) = band;
    let Ok(at) = index(which);

    let mut bands = self.bands;

    let slot = match bands.get_mut(at) {
      Some(slot) => slot,
      None => return Ok(self.clone()),
    };

    let level_2 = level.clamp(DARKEST, BRIGHTEST);

    *slot = Some(match *slot {
      Some(was) => was.within_limits_add(level_2).within_limits_divide(HALVES),
      None => level_2,
    });

    Ok(Levels { bands })
  }

  pub fn level_for(&self, band: Band) -> Result<Option<i64>, Never> {
    let Band(which) = band;
    let Ok(at) = index(which);

    let here = match self.bands.get(at) {
      Some(here) => *here,
      None => return Ok(None),
    };

    match here {
      Some(here_2) => Ok(Some(here_2)),
      None => self.between(which),
    }
  }

  fn between(&self, which: u32) -> Result<Option<i64>, Never> {
    let Ok(under) = self.under(which);
    let Ok(over) = self.over(which);

    Ok(match (under, over) {
      (Some(under_2), Some(over_2)) => {
        let Ok(climbed) = interpolate(under_2, over_2, which);

        Some(climbed)
      }
      (Some((_below, at_low)), None) => Some(at_low),
      (None, Some((_above, at_high))) => Some(at_high),
      (None, None) => None,
    })
  }

  pub fn read(held: &str) -> Result<Self, Never> {
    match Curve.decode(held) {
      Ok(levels) => Ok(levels),
      Err(_damaged_row) => {
        let Ok(mut levels) = Self::empty();

        for line in held.lines() {
          match levels.insert_line(line) {
            Ok(()) => {}
            Err(_invalid_sample) => continue,
          }
        }

        Ok(levels)
      }
    }
  }

  fn insert_line(&mut self, line: &str) -> Result<(), InvalidCurve> {
    let mut words = line.split_whitespace();
    let band = words.next().ok_or(InvalidCurve::Columns)?;
    let raw = words.next().ok_or(InvalidCurve::Columns)?;
    let checked = raw
      .parse::<i64>()
      .map_err(|_| InvalidCurve::Level)
      .and_then(checked_level)?;

    match words.next() {
      Some(_extra_column) => Err(InvalidCurve::Columns),
      None => self.insert_band(band, checked),
    }
  }

  fn insert_band(&mut self, band: &str, checked: i64) -> Result<(), InvalidCurve> {
    let which = Unsigned(0..=BANDS.within_limits_subtract(1))
      .decode(band)
      .map_err(|_| InvalidCurve::Band)?;
    let Ok(at) = index(which);
    let slot = self.bands.get_mut(at).ok_or(InvalidCurve::Band)?;

    match slot {
      Some(_earlier_sample) => Err(InvalidCurve::Duplicate),
      None => {
        *slot = Some(checked);
        Ok(())
      }
    }
  }

  pub fn serialize(&self) -> Result<String, Never> {
    Ok(
      self
        .bands
        .iter()
        .enumerate()
        .flat_map(|(at, held)| held.map(|level| format!("{at} {level}\n")))
        .collect(),
    )
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidCurve {
  Columns,
  Band,
  Duplicate,
  Level,
}

fn checked_level(level: i64) -> Result<i64, InvalidCurve> {
  match level {
    DARKEST..=BRIGHTEST => Ok(level),
    _ => Err(InvalidCurve::Level),
  }
}

#[doc = "One local calibration, with at most one sample per ambient light band."]
pub struct Curve;

impl Schema for Curve {
  type Value = Levels;
  type Encoded = str;
  type Requirements = ();
  type Error = InvalidCurve;
  type Description = (u32, std::ops::RangeInclusive<i64>);

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok((BANDS, DARKEST..=BRIGHTEST))
  }

  fn check(&self, value: &Levels) -> Result<(), InvalidCurve> {
    for &level in value.bands.iter().flatten() {
      checked_level(level)?;
    }

    Ok(())
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<Levels, InvalidCurve> {
    let Ok(mut levels) = Levels::empty();

    for line in encoded.lines() {
      levels.insert_line(line)?;
    }

    Ok(levels)
  }

  fn write(&self, value: &Levels, _: &mut ()) -> Result<String, InvalidCurve> {
    let Ok(text) = value.serialize();
    Ok(text)
  }
}

pub fn at(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_device_locations::Base::Configuration.application_under(home);

  Ok(ours.join(NAMED))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Standing {
  Loaded(Levels),
  Invalid(String),
}

#[must_use = "this effect does nothing until it is run"]
pub fn load<Files: Reader>(home: &Path) -> impl Effect<Standing, Never, Files> {
  move |files: &mut Files| {
    let Ok(at) = at(home);
    let Ok(held) = console_operating_system_atomic_writes::read(&at).run(files);

    Ok(match held {
      Stored::Text(said) => {
        let Ok(levels) = Levels::read(&said);

        Standing::Loaded(levels)
      }
      Stored::Absent => {
        let Ok(nothing) = Levels::empty();

        Standing::Loaded(nothing)
      }
      Stored::Failed(why) => Standing::Invalid(why),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn keep<Files: Writer>(home: &Path, levels: &Levels) -> impl Effect<(), Unwritten, Files> {
  move |files: &mut Files| {
    let Ok(at) = at(home);
    let written = Curve.encode(levels).map_err(|fault| {
      Unwritten::Filling(
        at.clone(),
        std::io::Error::other(format!("invalid calibration: {fault:?}")),
      )
    })?;

    console_operating_system_atomic_writes::whole_with_folders(&at, written.as_bytes()).run(files)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_curve_round_trips_sparse_bands_and_rejects_bad_samples() -> Result<(), InvalidCurve> {
    let held = "0 49\n4 389\n10 977\n";
    let levels = Curve.decode(held)?;
    let encoded = Curve.encode(&levels)?;
    assert_eq!(encoded.as_str(), held);
    assert_eq!(Curve.decode("11 49"), Err(InvalidCurve::Band));
    assert_eq!(Curve.decode("0 48"), Err(InvalidCurve::Level));
    assert_eq!(Curve.decode("4 978"), Err(InvalidCurve::Level));
    assert_eq!(Curve.decode("4 123 567"), Err(InvalidCurve::Columns));
    assert_eq!(Curve.decode("4 123\n4 567"), Err(InvalidCurve::Duplicate));
    let Ok(intact) = Levels::read("0 49\n11 345\n4 389\n3 2 3\n10 977\n");
    assert_eq!(intact, levels);
    Ok(())
  }
}
