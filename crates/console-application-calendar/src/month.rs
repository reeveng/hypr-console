//! Which month is being looked at, and the reading of the one `cal` draws.
//!
//! None of the arithmetic a calendar is made of is here, because none of it is
//! this desktop's to get right: which day a month starts on, how long February
//! is this year, and which day the week starts on in the language someone set
//! are three questions `cal` has answered correctly since before this machine
//! existed, in one process, in the locale it is run in. What is here is the
//! walk from one month to the next, which is the only thing a person pressing
//! the arrows beside the tabs is asking for, and the reading of what came back.
//!
//! A month is read as columns rather than as words between spaces, because the
//! blanks are where the answer is: a week beginning on a Wednesday is three
//! empty columns and then a 1, and a line split on whitespace says only that
//! it has five days in it and not which five. Each column is three characters
//! wide, and the first line of the answer -- the month and the year,
//! centered -- is what the tab says, so the words stay the
//! locale's rather than being spelled again here.

#[cfg(not(any(feature = "desktop", test)))]
use alloc::{
  string::{String, ToString},
  vec::Vec,
};
use console_core_never::Never;

pub const WEEK: u32 = 7;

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
  pub said: String,
  pub weekdays: Vec<String>,
  pub weeks: Vec<Vec<String>>,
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
      match ::core::primitive::bool::then_some(self.month >= A_YEAR, ()) {
        ::core::option::Option::Some(()) => Month {
          year: self.year.saturating_add(1),
          month: THE_FIRST_MONTH,
        },
        ::core::option::Option::None => Month {
          year: self.year,
          month: self.month.saturating_add(1),
        },
      },
    )
  }

  pub fn before(self) -> Result<Self, Never> {
    Ok(
      match ::core::primitive::bool::then_some(self.month <= THE_FIRST_MONTH, ()) {
        ::core::option::Option::Some(()) => Month {
          year: self.year.saturating_sub(1),
          month: A_YEAR,
        },
        ::core::option::Option::None => Month {
          year: self.year,
          month: self.month.saturating_sub(1),
        },
      },
    )
  }

  pub fn add_months(self, by: i32) -> Result<Self, Never> {
    let mut at = self;

    for _month in 0..by.saturating_abs() {
      let Ok(stepped) = match ::core::primitive::bool::then_some(by > 0, ()) {
        ::core::option::Option::Some(()) => at.after(),
        ::core::option::Option::None => at.before(),
      };

      at = stepped;
    }

    Ok(at)
  }

  pub fn holds(self, day: Day) -> Result<Holds, Never> {
    Ok(
      match ::core::primitive::bool::then_some(
        self.year == day.year && self.month == day.month,
        (),
      ) {
        ::core::option::Option::Some(()) => Holds::Yes,
        ::core::option::Option::None => Holds::No,
      },
    )
  }

  pub fn marks(self, printed: &str, today: Day) -> Result<Mark, Never> {
    let Ok(holds) = self.holds(today);

    match holds {
      Holds::No => return Ok(Mark::Ordinary),
      Holds::Yes => {}
    }

    Ok(
      match (printed.parse::<i32>() == Ok(today.day)).then_some(()) {
        Some(()) => Mark::Today,
        None => Mark::Ordinary,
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

pub fn read(said: &str) -> Result<Grid, Never> {
  let mut lines = said.lines();

  let over = match lines.next() {
    Some(line) => line.trim().to_string(),
    None => String::new(),
  };

  let weekdays = match lines.next() {
    Some(line) => {
      let Ok(cells) = cells(line);

      cells
    }
    None => Vec::new(),
  };

  let weeks = lines
    .filter(|line| !line.trim().is_empty())
    .map(|line| {
      let Ok(cells) = cells(line);

      cells
    })
    .collect();

  Ok(Grid {
    said: over,
    weekdays,
    weeks,
  })
}

fn cells(line: &str) -> Result<Vec<String>, Never> {
  let letters: Vec<char> = line.chars().collect();
  let mut printed = letters.chunks(3);
  let mut cells = Vec::new();

  for _weekday in 0..WEEK {
    let cell = match printed.next() {
      Some(field) => field.iter().collect::<String>().trim().to_string(),
      None => String::new(),
    };

    cells.push(cell);
  }

  Ok(cells)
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
  use std::error::Error;

  const OCTOBER: &str = r"    October 2026    
Su Mo Tu We Th Fr Sa
             1  2  3
 4  5  6  7  8  9 10
11 12 13 14 15 16 17
18 19 20 21 22 23 24
25 26 27 28 29 30 31
                    
";

  fn week(grid: &Grid, at: u32) -> Result<&[String], Box<dyn Error>> {
    let Ok(position) = console_core_number_conversion::index(at);

    match grid.weeks.get(position) {
      Some(week) => Ok(week),
      None => Err(Box::from(format!("the grid has no week {at}"))),
    }
  }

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
  fn a_week_that_starts_mid_week_keeps_the_days_under_their_own_names()
  -> Result<(), Box<dyn Error>> {
    let Ok(grid) = read(OCTOBER);

    assert_eq!(grid.said, "October 2026");
    assert_eq!(grid.weekdays, ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]);

    let days = week(&grid, 0)?;

    assert_eq!(days, ["", "", "", "", "1", "2", "3"]);

    for said in &grid.weeks {
      let wide = u32::try_from(said.len())?;

      assert_eq!(wide, WEEK, "a week is seven columns wide whatever is in it");
    }

    Ok(())
  }

  #[test]
  fn a_month_is_read_without_the_blank_line_under_it() -> Result<(), Box<dyn Error>> {
    let Ok(grid) = read(OCTOBER);

    assert_eq!(grid.weeks.len(), 5);

    let days = week(&grid, 4)?;

    assert_eq!(days, ["25", "26", "27", "28", "29", "30", "31"]);

    Ok(())
  }

  #[test]
  fn a_month_nothing_drew_is_a_month_with_nothing_in_it() {
    let Ok(grid) = read("");

    assert_eq!(grid, Grid::default());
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
