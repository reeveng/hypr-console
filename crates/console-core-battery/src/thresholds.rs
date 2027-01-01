//! Three dependent percentages. Strict callers reject impossible combinations.
//! Existing files recover each malformed number separately and clamp once
//! after all three values are known, preserving the original priority.

use super::{EVERY, Levels, Step, UnreadLevel};
use alloc::string::String;
use console_core_never::Never;
use console_core_schema::{Codec, Schema};

pub struct Thresholds;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidLevels {
  Number(Step),
  OutsideBounds,
}

impl Thresholds {
  pub(super) fn parse<Fault>(
    said: &str,
    mut invalid: impl FnMut(Step, UnreadLevel<'_>) -> Result<(), Fault>,
  ) -> Result<Levels, Fault> {
    let Ok(settings) = console_core_initialization_files::assignments(said);
    let mut levels = Levels::default();

    for step in EVERY {
      let Ok(key) = step.key();
      let found = settings.iter().find(|(named, _)| named == key);
      let value = match found {
        Some((_, value)) => value,
        None => continue,
      };

      match value.parse() {
        Ok(level) => {
          let Ok(()) = levels.assign(step, level);
        }
        Err(fault) => invalid(step, UnreadLevel { key, value, fault })?,
      }
    }

    Ok(levels)
  }
}

impl Schema for Thresholds {
  type Value = Levels;
  type Encoded = str;
  type Description = &'static [Step];
  type Requirements = ();
  type Error = InvalidLevels;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(&EVERY)
  }

  fn check(&self, value: &Levels) -> Result<(), InvalidLevels> {
    let Ok(normalized) = value.sane();
    (normalized == *value)
      .then_some(())
      .ok_or(InvalidLevels::OutsideBounds)
  }

  fn read(&self, said: &str, _: &mut ()) -> Result<Levels, InvalidLevels> {
    Self::parse(said, |step, _| Err(InvalidLevels::Number(step)))
  }

  fn write(&self, value: &Levels, _: &mut ()) -> Result<String, InvalidLevels> {
    let mut output = String::new();

    for step in EVERY {
      let Ok(key) = step.key();
      let Ok(level) = value.at(step);
      let Ok(bounds) = value.bounds(step);
      let text = bounds
        .encode(&level)
        .map_err(|_| InvalidLevels::OutsideBounds)?;
      output.push_str(key);
      output.push('=');
      output.push_str(&text);
      output.push('\n');
    }

    Ok(output)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::laws;

  #[test]
  fn strict_and_recovery_decoding_share_the_same_assignments() {
    let text = "battery-low=9\nbattery-lower=8\nbattery-low=55\nother=25";
    let Ok(levels) = Levels::read(text);
    assert_eq!(levels.low, 9);
    assert_eq!(Thresholds.decode(text), Ok(levels));
    assert_eq!(laws::round_trip(&Thresholds, &levels), Ok(()));
    assert_eq!(
      Thresholds.decode("battery-low=4"),
      Err(InvalidLevels::OutsideBounds)
    );
    assert_eq!(
      Thresholds.decode("battery-protect=bad"),
      Err(InvalidLevels::Number(Step::Protect))
    );
  }

  #[test]
  fn malformed_values_do_not_erase_valid_neighbours() {
    let text = "battery-low=bad\nbattery-lower=8\nbattery-protect=-1";
    assert_eq!(
      Levels::read(text),
      Ok(Levels {
        low: 25,
        lower: 8,
        protect: 0
      })
    );
    assert_eq!(
      Thresholds.encode(&Levels {
        low: 25,
        lower: 26,
        protect: 0
      }),
      Err(InvalidLevels::OutsideBounds)
    );
  }
}

#[cfg(kani)]
mod proofs {
  use super::*;

  #[kani::proof]
  fn normalization_and_every_single_edit_keep_the_thresholds_ordered() {
    let levels = Levels {
      low: kani::any(),
      lower: kani::any(),
      protect: kani::any(),
    };
    let Ok(normal) = levels.sane();
    let Ok(twice) = normal.sane();
    assert!(normal == twice);
    let step = match kani::any::<u8>() {
      0 => Step::Low,
      1 => Step::Lower,
      _ => Step::Protect,
    };
    let Ok(next) = levels.with(step, kani::any());
    assert!(0 <= next.protect);
    assert!(next.protect <= next.lower);
    assert!(next.lower <= next.low);
    assert!(next.low <= 100);
    assert!(Thresholds.check(&next).is_ok());
  }
}
