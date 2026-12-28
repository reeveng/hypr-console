//! Gregorian calendar in UTC for the native session. Week starts on Monday.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
use alloc::{
  format,
  string::{String, ToString},
  vec::Vec,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
pub use console_operating_system_calendar::{Calendar, Date, Grid, Month};
use console_operating_system_wall_clock::{UnixTime, WallClock};
use core::{cmp::Ordering, fmt};

pub struct Utc<M>(pub M);

#[derive(Debug, PartialEq, Eq)]
pub struct OutOfRange;

impl fmt::Display for OutOfRange {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str("expected a Gregorian month in years 1970 through 9999")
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
    (1970..=9999, 2) => february(year),
    (1970..=9999, 4 | 6 | 9 | 11) => Ok(30),
    (1970..=9999, 1..=12) => Ok(31),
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

fn absolute_day(time: UnixTime) -> Result<i32, OutOfRange> {
  let elapsed = match time {
    UnixTime::SinceEpoch(duration) => duration,
    UnixTime::BeforeEpoch(_) => return Err(OutOfRange),
  };
  let days_since = i32::try_from(elapsed.as_secs().div_euclid(86400)).map_err(|_| OutOfRange)?;
  let Ok(epoch) = prior(1970);
  epoch.checked_add(days_since).ok_or(OutOfRange)
}

fn year_at(absolute: i32) -> Result<i32, Never> {
  let mut year = 1970_i32;

  for step in (0..13).rev() {
    let candidate = year.within_limits_add(1_i32.wrapping_shl(step));
    let Ok(start) = prior(candidate);
    year = match (candidate, start.cmp(&absolute)) {
      (..=9999, Ordering::Less | Ordering::Equal) => candidate,
      _ => year,
    };
  }

  Ok(year)
}

fn date_at(absolute: i32) -> Result<Date, OutOfRange> {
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

impl<M: WallClock> Calendar for Utc<M> {
  type Error = OutOfRange;

  fn today(&self) -> Result<Date, OutOfRange> {
    let Ok(now) = self.0.now();
    let absolute = absolute_day(now)?;
    date_at(absolute)
  }

  fn grid(&self, at: Month) -> Result<Grid, OutOfRange> {
    let length = days(at)?;
    let start = first_weekday(at)?;
    let Ok(weeks) = cells(start.within_limits_add(1)..=start.within_limits_add(length));
    Ok(Grid {
      said: format!("{:04}-{:02}", at.year, at.number),
      weekdays: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
        .into_iter()
        .map(String::from)
        .collect(),
      weeks,
    })
  }
}
