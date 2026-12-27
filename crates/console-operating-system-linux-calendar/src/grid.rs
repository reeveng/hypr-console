//! Decode the columns printed by the Linux calendar command.

use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system_calendar::{Grid, WEEK};

pub(super) fn read(said: &str) -> Result<Grid, Never> {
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
    .reject(|line| line.trim().is_empty())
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

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  const OCTOBER: &str = concat!(
    "    October 2026    \n",
    "Su Mo Tu We Th Fr Sa\n",
    "             1  2  3\n",
    " 4  5  6  7  8  9 10\n",
    "11 12 13 14 15 16 17\n",
    "18 19 20 21 22 23 24\n",
    "25 26 27 28 29 30 31\n",
    "                    \n",
  );

  fn week(grid: &Grid, at: u32) -> Result<&[String], Box<dyn Error>> {
    let Ok(position) = console_core_number_conversion::index(at);

    match grid.weeks.get(position) {
      Some(week) => Ok(week),
      None => Err(Box::from(format!("the grid has no week {at}"))),
    }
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
}
