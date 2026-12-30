//! Proleptic Gregorian dates and seven-column grids. Providers supply labels
//! in Monday-first order and select which weekday starts the displayed week.
use super::{Date, Grid, Month};
use alloc::{
  string::{String, ToString},
  vec::Vec,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
use core::{cmp::Ordering, fmt};

#[derive(Debug, PartialEq, Eq)]
pub struct OutOfRange;

impl fmt::Display for OutOfRange {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str("expected a Gregorian month in years 1 through 9999")
  }
}

fn february(year: i32) -> Result<i32, OutOfRange> {
  Ok(
    match (
      year.rem_euclid(400),
      year.rem_euclid(100),
      year.rem_euclid(4),
    ) {
      (0, _, _) => 29,
      (_, 0, _) => 28,
      (_, _, 0) => 29,
      _ => 28,
    },
  )
}

fn days(Month { year, number }: Month) -> Result<i32, OutOfRange> {
  match (year, number) {
    (1..=9999, 2) => february(year),
    (1..=9999, 4 | 6 | 9 | 11) => Ok(30),
    (1..=9999, 1..=12) => Ok(31),
    _ => Err(OutOfRange),
  }
}

#[doc = "Count completed days since Monday, January 1 of year 1."]
fn prior(year: i32) -> Result<i32, Never> {
  let n = year.within_limits_subtract(1);
  Ok(
    n.within_limits_multiply(365)
      .within_limits_add(n.div_euclid(4))
      .within_limits_subtract(n.div_euclid(100))
      .within_limits_add(n.div_euclid(400)),
  )
}

fn year_at(absolute: i32) -> Result<i32, Never> {
  let mut year = 1_i32;

  for step in (0..14).rev() {
    let candidate = year.within_limits_add(1_i32.wrapping_shl(step));
    let Ok(start) = prior(candidate);
    year = match (candidate, start.cmp(&absolute)) {
      (..=9999, Ordering::Less | Ordering::Equal) => candidate,
      _ => year,
    };
  }

  Ok(year)
}

pub fn since_epoch(elapsed: u64) -> Result<Date, OutOfRange> {
  let days_since = i32::try_from(elapsed.div_euclid(86400)).map_err(|_| OutOfRange)?;
  let Ok(epoch) = prior(1970);
  let absolute = epoch.checked_add(days_since).ok_or(OutOfRange)?;
  let Ok(year) = year_at(absolute);
  let Ok(start) = prior(year);
  let mut left = absolute.within_limits_subtract(start);

  for month in 1..=12 {
    let length = days(Month {
      year,
      number: month,
    })?;

    match left.cmp(&length) {
      Ordering::Less => {
        return Ok(Date {
          year,
          month,
          day: left.within_limits_add(1),
        });
      }
      Ordering::Equal | Ordering::Greater => left = left.within_limits_subtract(length),
    }
  }

  Err(OutOfRange)
}

fn first_weekday(at: Month) -> Result<i32, OutOfRange> {
  let Ok(mut offset) = prior(at.year);

  for number in 1..at.number {
    let length = days(Month {
      year: at.year,
      number,
    })?;
    offset = offset.within_limits_add(length);
  }

  Ok(offset.rem_euclid(7))
}

fn cells(range: core::ops::RangeInclusive<i32>) -> Result<Vec<Vec<String>>, Never> {
  let mut weeks = Vec::new();

  for row in (0_i32..*range.end()).step_by(7) {
    let week = (1..=7).map(|column| {
      let position = row.within_limits_add(column);

      match console_core_arithmetic::checked_in(position, range.clone()) {
        Ok(day) => day
          .within_limits_subtract(*range.start())
          .within_limits_add(1)
          .to_string(),
        Err(_padding) => String::new(),
      }
    });
    weeks.push(week.collect());
  }

  Ok(weeks)
}

impl Month {
  /// Monday is zero, Sunday is six.
  pub fn gregorian(
    self,
    said: String,
    mut weekdays: [String; 7],
    first: u8,
  ) -> Result<Grid, OutOfRange> {
    let length = days(self)?;
    let weekday = first_weekday(self)?;
    let shift = match first {
      0..=6 => i32::from(first),
      _ => return Err(OutOfRange),
    };
    let start = weekday.within_limits_subtract(shift).rem_euclid(7);
    let Ok(weeks) = cells(start.within_limits_add(1)..=start.within_limits_add(length));
    weekdays.rotate_left(first.into());
    Ok(Grid {
      said,
      weekdays: Vec::from(weekdays),
      weeks,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn month_boundaries_and_centuries() -> Result<(), OutOfRange> {
    for (year, expected) in [(1900, "28"), (2000, "29"), (2100, "28")] {
      let grid = Month { year, number: 2 }.gregorian(String::new(), Default::default(), 0)?;
      assert_eq!(
        grid
          .weeks
          .iter()
          .flatten()
          .rfind(|day| !day.is_empty())
          .map(String::as_str),
        Some(expected)
      );
    }
    for (year, number) in [(0, 1), (10000, 1), (2024, 0), (2024, i32::MAX)] {
      assert_eq!(
        Month { year, number }.gregorian(String::new(), Default::default(), 0),
        Err(OutOfRange)
      );
    }
    assert_eq!(
      since_epoch(253402300799),
      Ok(Date {
        year: 9999,
        month: 12,
        day: 31
      })
    );
    assert_eq!(since_epoch(253402300800), Err(OutOfRange));
    Ok(())
  }
}
