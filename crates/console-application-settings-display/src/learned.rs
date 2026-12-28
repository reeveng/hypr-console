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

use console_core_atomic_writes::{Effect, Reader, Stored, Unwritten, Writer};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

use crate::light::Lit;
use crate::screen::{BRIGHTEST, DARKEST};

pub const NAMED: &str = "learned-brightness";

pub const ASKED: &str = "follow-light";

pub const EDGES: [i64; 10] = [1, 3, 10, 30, 100, 300, 1000, 3000, 10000, 30000];

pub const BANDS: u32 = 11;

pub const HALVES: i64 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Band(pub u32);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Levels {
  pub bands: Vec<Option<i64>>,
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
    Ok(Levels {
      bands: (0..BANDS).map(|_| None).collect(),
    })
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

    let mut bands = self.bands.clone();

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
    let Ok(nothing) = Levels::empty();

    held.lines().try_fold(nothing, read_line)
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

fn whole_number(word: Option<&str>) -> Result<Option<u32>, Never> {
  Ok(match word.map(str::parse::<u32>) {
    Some(Ok(value)) => Some(value),
    None => None,
    Some(Err(_not_a_number)) => None,
  })
}

fn signed_number(word: Option<&str>) -> Result<Option<i64>, Never> {
  Ok(match word.map(str::parse::<i64>) {
    Some(Ok(value)) => Some(value),
    None => None,
    Some(Err(_not_a_number)) => None,
  })
}

fn read_pair(line: &str) -> Result<Option<(u32, i64)>, Never> {
  let mut said = line.split_whitespace();

  let which = match whole_number(said.next()) {
    Ok(Some(which)) => which,
    Ok(None) => return Ok(None),
  };

  let Ok(number) = signed_number(said.next());

  Ok(number.map(|level| (which, level)))
}

fn stored_level(levels: Levels, which: u32, level: i64) -> Result<Levels, Never> {
  let mut bands = levels.bands.clone();
  let Ok(which_2) = index(which);

  Ok(match bands.get_mut(which_2) {
    Some(slot) => {
      *slot = Some(level.clamp(DARKEST, BRIGHTEST));

      Levels { bands }
    }
    None => levels,
  })
}

fn read_line(levels: Levels, line: &str) -> Result<Levels, Never> {
  match read_pair(line) {
    Ok(Some((which, level))) => stored_level(levels, which, level),
    Ok(None) => Ok(levels),
  }
}

pub fn at(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_core_places::Base::Configuration.application_under(home);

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
    let Ok(held) = console_core_atomic_writes::read(&at).run(files);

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Following {
  Yes,
  No,
}

impl Following {
  pub fn read(held: &str) -> Result<Self, Never> {
    Ok(match held.trim() {
      "no" => Following::No,
      _nothing_said_or_anything_else => Following::Yes,
    })
  }

  pub fn other(self) -> Result<Self, Never> {
    Ok(match self {
      Following::Yes => Following::No,
      Following::No => Following::Yes,
    })
  }

  pub fn as_str(self) -> Result<&'static str, Never> {
    Ok(match self {
      Following::Yes => "yes",
      Following::No => "no",
    })
  }
}

pub fn asked_at(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_core_places::Base::Configuration.application_under(home);

  Ok(ours.join(ASKED))
}

#[must_use = "this effect does nothing until it is run"]
pub fn following<Files: Reader>(home: &Path) -> impl Effect<Following, Never, Files> {
  move |files: &mut Files| {
    let Ok(at) = asked_at(home);
    let Ok(held) = console_core_atomic_writes::read(&at).run(files);

    match held {
      Stored::Text(said) => Following::read(&said),
      Stored::Absent | Stored::Failed(_) => Ok(Following::Yes),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn keep<Files: Writer>(home: &Path, levels: &Levels) -> impl Effect<(), Unwritten, Files> {
  move |files: &mut Files| {
    let Ok(at) = at(home);
    let Ok(written) = levels.serialize();

    console_core_atomic_writes::whole(&at, written.as_bytes()).run(files)
  }
}
