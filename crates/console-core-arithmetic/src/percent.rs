//! A whole percentage in the inclusive range 0 to 100.
//!
//! Parsing and `of` reject out-of-range values. `clamped` bounds a reading.
//! Resource ratios round half up and are absent for an empty total.
//! Progress counts complete points and starts at zero for an empty total.
//! Scaling back to a count uses the same two rounding rules.

use crate::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_never::Never;
use core::str::FromStr;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "the default is zero percent, the valid starting point for saved progress"
  )
)]
pub struct Percent(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidPercent {
  InvalidInteger,
  OutsideRange,
}

impl FromStr for Percent {
  type Err = InvalidPercent;

  fn from_str(text: &str) -> Result<Self, Self::Err> {
    let number = text
      .parse::<i64>()
      .map_err(|_| InvalidPercent::InvalidInteger)?;
    let byte = u8::try_from(number).map_err(|_| InvalidPercent::OutsideRange)?;
    let Ok(percent) = Self::of(byte);
    percent.ok_or(InvalidPercent::OutsideRange)
  }
}

impl Percent {
  pub const ZERO: Self = Self(0);
  pub const FULL: Self = Self(100);

  pub const fn of(whole_percent: u8) -> Result<Option<Self>, Never> {
    Ok(match whole_percent {
      0..=100 => Some(Self(whole_percent)),
      101..=u8::MAX => None,
    })
  }

  pub fn clamped<T>(whole_percent: T) -> Result<Self, Never>
  where
    i128: From<T>,
  {
    Ok(match u8::try_from(i128::from(whole_percent).max(0)) {
      Ok(value) => Self(value.min(Self::FULL.0)),
      Err(_past_full) => Self::FULL,
    })
  }

  pub const fn get(self) -> Result<u8, Never> {
    Ok(self.0)
  }

  pub fn ratio(portion: Portion) -> Result<Option<Self>, Never> {
    match portion.total {
      0 => Ok(None),
      1.. => portion.percent(Rounding::Nearest).map(Some),
    }
  }

  pub fn ratio_floor_or_zero(portion: Portion) -> Result<Self, Never> {
    portion.percent(Rounding::Down)
  }

  pub fn scale_floor(self, total: u64) -> Result<u64, Never> {
    self.scale(total, Rounding::Down)
  }

  pub fn scale_nearest(self, total: u64) -> Result<u64, Never> {
    self.scale(total, Rounding::Nearest)
  }

  fn scale(self, total: u64, rounding: Rounding) -> Result<u64, Never> {
    let portion = Portion {
      used: u64::from(self.0),
      total: u64::from(Self::FULL.0),
    };
    portion.scaled(total, rounding)
  }
}

impl core::fmt::Display for Percent {
  fn fmt(&self, output: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    self.0.fmt(output)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Portion {
  pub used: u64,
  pub total: u64,
}

enum Rounding {
  Down,
  Nearest,
}

impl Portion {
  fn percent(self, rounding: Rounding) -> Result<Percent, Never> {
    let Ok(points) = self.scaled(u64::from(Percent::FULL.0), rounding);
    Percent::clamped(points)
  }

  fn scaled(self, scale: u64, rounding: Rounding) -> Result<u64, Never> {
    let total = u128::from(self.total);
    let offset = match rounding {
      Rounding::Down => 0,
      Rounding::Nearest => total.div_euclid(2),
    };
    let numerator = u128::from(self.used.min(self.total))
      .within_limits_multiply(u128::from(scale))
      .within_limits_add(offset);

    Ok(match numerator.checked_div(total).map(u64::try_from) {
      Some(Ok(count)) => count,
      Some(Err(_past_scale)) => scale,
      None => 0,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::WithinLimitsSubtract;

  #[test]
  fn input_is_checked_and_readings_are_clamped() {
    for number in 0..=u8::MAX {
      let Ok(value) = Percent::of(number);
      assert_eq!(
        value.map(Percent::get),
        (number <= 100).then_some(Ok(number))
      );
      assert_eq!(Percent::clamped(number), Ok(Percent(number.min(100))));
    }

    assert_eq!(Percent::clamped(i64::MIN), Ok(Percent::ZERO));
    assert_eq!(Percent::clamped(u64::MAX), Ok(Percent::FULL));
    assert_eq!("+100".parse(), Ok(Percent::FULL));
    assert_eq!("-0".parse(), Ok(Percent::ZERO));

    for text in ["-1", "101", "256"] {
      assert_eq!(text.parse::<Percent>(), Err(InvalidPercent::OutsideRange));
    }

    assert_eq!(
      "12%".parse::<Percent>(),
      Err(InvalidPercent::InvalidInteger)
    );
  }

  #[test]
  fn ratios_count_complete_points_or_round_half_up() {
    for used in 0..=255_u64 {
      for total in 0..=255_u64 {
        let portion = Portion { used, total };
        let Ok(down) = Percent::ratio_floor_or_zero(portion);
        let Ok(nearest) = Percent::ratio(portion);

        match total {
          0 => assert_eq!((down, nearest), (Percent::ZERO, None)),
          1.. => {
            let points = used.within_limits_multiply(100);
            let complete = points.div_euclid(total);
            let remainder = points.rem_euclid(total);
            let extra = u64::from(remainder >= total.div_ceil(2));
            assert_eq!(u64::from(down.0), complete.min(100));
            assert_eq!(
              nearest.map(|p| u64::from(p.0)),
              Some(complete.within_limits_add(extra).min(100))
            );
          }
        }
      }
    }
  }

  #[test]
  fn scaling_counts_whole_units_or_the_nearest_unit() {
    for points in 0..=100 {
      let percent = Percent(points);

      for total in 0..=255_u64 {
        let product = total.within_limits_multiply(u64::from(points));
        let whole = product.div_euclid(100);
        let extra = u64::from(product.rem_euclid(100) >= 50);
        assert_eq!(percent.scale_floor(total), Ok(whole));
        assert_eq!(
          percent.scale_nearest(total),
          Ok(whole.within_limits_add(extra))
        );
      }
    }
  }

  #[test]
  fn scaling_preserves_endpoints_and_half_steps_even_at_full_width() {
    let almost = Portion {
      used: u64::MAX.within_limits_subtract(1),
      total: u64::MAX,
    };
    assert_eq!(Percent::ratio(almost), Ok(Some(Percent::FULL)));
    assert_eq!(Percent::ratio_floor_or_zero(almost), Ok(Percent(99)));
    assert_eq!(Percent::FULL.scale_nearest(u64::MAX), Ok(u64::MAX));
    assert_eq!(
      Percent(50).scale_floor(u64::MAX),
      Ok(u64::MAX.div_euclid(2))
    );
    assert_eq!(
      Percent(50).scale_nearest(u64::MAX),
      Ok(u64::MAX.div_ceil(2))
    );
  }
}
