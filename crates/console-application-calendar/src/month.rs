//! Month navigation and current-day highlighting for the calendar panel.

use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
pub use console_operating_system_calendar::{Grid, WEEK};

const A_YEAR: i32 = 12;

const THE_FIRST_MONTH: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
  pub year: i32,
  pub month: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
  pub year: i32,
  pub month: i32,
  pub day: i32,
}

pub trait Source {
  type Error: core::fmt::Display;

  fn today(&self) -> Result<Day, Self::Error>;

  fn grid(&self, at: Month) -> Result<Grid, Self::Error>;
}

impl Day {
  pub fn read(said: &str) -> Result<Option<Day>, Never> {
    let Ok(date) = console_core_time::Date::from_words(said);

    Ok(date.map(Self::from))
  }

  pub fn month(self) -> Result<Month, Never> {
    Ok(Month {
      year: self.year,
      month: self.month,
    })
  }
}

impl Month {
  pub fn after(self) -> Result<Self, Never> {
    Ok(
      match ::core::cmp::PartialOrd::partial_cmp(&(self.month), &(A_YEAR)) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => Month {
          year: self.year.within_limits_add(1),
          month: THE_FIRST_MONTH,
        },
        Some(::core::cmp::Ordering::Less) | None => Month {
          year: self.year,
          month: self.month.within_limits_add(1),
        },
      },
    )
  }

  pub fn before(self) -> Result<Self, Never> {
    Ok(
      match ::core::cmp::PartialOrd::partial_cmp(&(self.month), &(THE_FIRST_MONTH)) {
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => Month {
          year: self.year.within_limits_subtract(1),
          month: A_YEAR,
        },
        Some(::core::cmp::Ordering::Greater) | None => Month {
          year: self.year,
          month: self.month.within_limits_subtract(1),
        },
      },
    )
  }

  pub fn add_months(self, by: i32) -> Result<Self, Never> {
    let mut at = self;

    for _month in 0..by.within_limits_absolute_value() {
      let Ok(stepped) = match ::core::cmp::PartialOrd::partial_cmp(&(by), &(0)) {
        Some(::core::cmp::Ordering::Greater) => at.after(),
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => at.before(),
      };

      at = stepped;
    }

    Ok(at)
  }

  pub fn holds(self, day: Day) -> Result<Holds, Never> {
    Ok(Holds::from(
      (&self.year, &self.month) == (&day.year, &day.month),
    ))
  }

  pub fn marks(self, printed: &str, today: Day) -> Result<Mark, Never> {
    let Ok(holds) = self.holds(today);

    match holds {
      Holds::No => return Ok(Mark::Ordinary),
      Holds::Yes => {}
    }

    Ok(
      match Equality::from(printed.parse::<i32>() == Ok(today.day)) {
        Equality::Equal => Mark::Today,
        Equality::Unequal => Mark::Ordinary,
      },
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
  Today,
  Ordinary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
  Yes,
  No,
}

impl From<bool> for Holds {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl From<console_core_time::Date> for Day {
  fn from(date: console_core_time::Date) -> Self {
    Self {
      year: date.year,
      month: date.month,
      day: date.day,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_month_after_december_is_january_of_the_next_year() {
    let Ok(after) = Month {
      year: 2026,
      month: 12,
    }
    .after();

    assert_eq!(
      after,
      Month {
        year: 2027,
        month: 1
      }
    );

    let Ok(before) = Month {
      year: 2027,
      month: 1,
    }
    .before();

    assert_eq!(
      before,
      Month {
        year: 2026,
        month: 12
      }
    );
  }

  #[test]
  fn a_year_of_steps_either_way_comes_back_to_the_month_it_started_in() {
    let from = Month {
      year: 2026,
      month: 9,
    };

    let Ok(on) = from.add_months(12);
    let Ok(back) = on.add_months(-12);

    assert_eq!(
      on,
      Month {
        year: 2027,
        month: 9
      }
    );
    assert_eq!(back, from);
  }

  #[test]
  fn standing_still_is_not_a_step() {
    let from = Month {
      year: 2026,
      month: 9,
    };

    let Ok(nowhere) = from.add_months(0);

    assert_eq!(nowhere, from);
  }

  #[test]
  fn the_month_a_day_is_in_is_the_only_one_that_holds_it() {
    let day = Day {
      year: 2026,
      month: 10,
      day: 9,
    };
    let Ok(at) = day.month();
    let Ok(holds) = at.holds(day);
    let Ok(next) = at.after();
    let Ok(elsewhere) = next.holds(day);

    assert_eq!(holds, Holds::Yes);
    assert_eq!(elsewhere, Holds::No);
  }

  #[test]
  fn the_day_the_machine_said_is_read_through_the_noughts_in_front_of_it() {
    let Ok(day) = Day::read("2026 09 07");

    assert_eq!(
      day,
      Some(Day {
        year: 2026,
        month: 9,
        day: 7
      })
    );
  }

  #[test]
  fn a_machine_that_would_not_say_what_day_it_is_is_not_a_day_in_1970() {
    let Ok(nothing) = Day::read("");

    assert_eq!(nothing, None);

    let Ok(half) = Day::read("2026 09");

    assert_eq!(half, None);
  }

  #[test]
  fn today_is_lit_only_in_the_month_that_holds_it() {
    let today = Day {
      year: 2026,
      month: 10,
      day: 9,
    };
    let Ok(at) = today.month();
    let Ok(next) = at.after();

    let Ok(lit) = at.marks("9", today);
    let Ok(elsewhere) = next.marks("9", today);
    let Ok(another) = at.marks("8", today);
    let Ok(blank) = at.marks("", today);

    assert_eq!(lit, Mark::Today);
    assert_eq!(elsewhere, Mark::Ordinary);
    assert_eq!(another, Mark::Ordinary);
    assert_eq!(blank, Mark::Ordinary);
  }
}
