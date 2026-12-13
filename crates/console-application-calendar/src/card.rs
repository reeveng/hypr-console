//! A month, drawn.
//!
//! ```text
//!     calendar-panel
//! ```
//!
//! The bar's clock opens the current month. The panel's tab strip can walk
//! either way from there, adding another month as it approaches either end.
//! Each month's tab carries the localized name and year. The rows
//! start with the weekday names and highlight today in the month that holds it.

use console_core_arguments::{Command, Operands};
use console_core_never::Never;
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::{Active, Cell, Neighbor, Page, Row, Rows};

use crate::month::{Day, Grid, Mark, Month, Source};

pub const WHO: &str = "calendar-panel";

const DOOR: &str = "calendar";

const NO_DAY: &str = "Date Unavailable";

pub const COMMAND: Command = Command {
  name: "calendar-panel",
  about: "the calendar",
  flags: &[],
  operands: Operands::None,
};

pub fn door(_argv: &[String]) -> Result<Door, Never> {
  Door::closing(DOOR)
}

pub fn card(_argv: &[String]) -> Result<Card, Never> {
  let Ok(calendar) = console_operating_system_calendar_local::local();

  match calendar {
    Some(source) => card_with(crate::local::LocalCalendar(source)),
    None => unavailable(),
  }
}

pub fn card_with(source: impl Source + Clone + Send + Sync + 'static) -> Result<Card, Never> {
  let Ok(now) = today(&source);
  let at = match now {
    Some(day) => {
      let Ok(month) = day.month();
      month
    }
    None => return unavailable(),
  };
  let Ok(opening) = month_page(at, &source);
  let current = match opening {
    Some(page) => page,
    None => return unavailable(),
  };
  let title = current.title.clone();
  let Ok(card) = Card::new(move || {
    let Ok(before) = neighbor(at, Neighbor::Before, &source);
    let Ok(after) = neighbor(at, Neighbor::After, &source);

    before.into_iter().chain([current]).chain(after).collect()
  });

  card.opening_at(Some(&title))
}

fn unavailable() -> Result<Card, Never> {
  Card::new(|| {
    let Ok(page) = Page::new(NO_DAY, Rows::Fixed(Vec::new()));
    vec![page]
  })
}

fn neighbor(
  at: Month,
  direction: Neighbor,
  source: &(impl Source + Clone + Send + Sync + 'static),
) -> Result<Option<Page>, Never> {
  let Ok(month) = match direction {
    Neighbor::Before => at.before(),
    Neighbor::After => at.after(),
  };

  match (month.year > 0 && month != at).then_some(month) {
    Some(available) => month_page(available, source),
    None => Ok(None),
  }
}

fn month_page(
  at: Month,
  source: &(impl Source + Clone + Send + Sync + 'static),
) -> Result<Option<Page>, Never> {
  match source.grid(at) {
    Ok(grid) => {
      let Ok(page) = tab(at, grid, source.clone());
      Ok(Some(page))
    }
    Err(fault) => {
      console_core_logging::warn!("Calendar could not load {}-{}: {fault}", at.year, at.month);
      Ok(None)
    }
  }
}

fn tab(
  at: Month,
  grid: Grid,
  source: impl Source + Clone + Send + Sync + 'static,
) -> Result<Page, Never> {
  let title = grid.said.clone();
  let clock = source.clone();
  let compute = move || {
    let Ok(now) = today(&clock);
    let Ok(rows) = rows(&grid, at, now);

    rows
  };
  let Ok(rows) = Rows::computed(compute.clone());
  let Ok(page) = Page::new(&title, rows);
  let Ok(preview) = page.meanwhile(compute);

  preview.with_neighbors(move |direction| neighbor(at, direction, &source))
}

fn rows(grid: &Grid, at: Month, today: Option<Day>) -> Result<Vec<Row>, Never> {
  let Ok(weekdays) = weekday_row(grid);
  let mut rows = vec![weekdays];

  for week in &grid.weeks {
    let Ok(row) = week_row(week, at, today);

    rows.push(row);
  }

  Ok(rows)
}

fn weekday_row(grid: &Grid) -> Result<Row, Never> {
  let mut cells = Vec::new();

  for weekday in &grid.weekdays {
    let Ok(cell) = Cell::new(weekday, Active::No);

    cells.push(cell);
  }

  Row::naming_cells(cells)
}

fn week_row(week: &[String], at: Month, today: Option<Day>) -> Result<Row, Never> {
  let mut cells = Vec::new();

  for day in week {
    let now = match today {
      Some(today_day) => {
        let Ok(mark) = at.marks(day, today_day);

        match mark {
          Mark::Today => Active::Yes,
          Mark::Ordinary => Active::No,
        }
      }
      None => Active::No,
    };
    let Ok(cell) = Cell::new(day, now);

    cells.push(cell);
  }

  Row::celled(cells)
}

fn today(source: &impl Source) -> Result<Option<Day>, Never> {
  match source.today() {
    Ok(day) => Ok(Some(day)),
    Err(fault) => {
      console_core_logging::warn!("Calendar could not read today's date: {fault}");
      Ok(None)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Clone, Copy)]
  struct January;

  impl Source for January {
    type Error = Never;

    fn today(&self) -> Result<Day, Never> {
      Ok(Day {
        year: 2027,
        month: 1,
        day: 2,
      })
    }

    fn grid(&self, at: Month) -> Result<Grid, Never> {
      let title = match at.month {
        12 => "December 2026",
        1 => "January 2027",
        2 => "February 2027",
        _another_month => "Another Month",
      };

      Ok(Grid {
        said: String::from(title),
        weekdays: ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
          .map(String::from)
          .to_vec(),
        weeks: vec![["", "", "", "", "", "1", "2"].map(String::from).to_vec()],
      })
    }
  }

  #[test]
  fn an_injected_calendar_opens_the_current_month_with_its_neighboring_months()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(card) = card_with(January);
    assert_eq!(card.start.as_deref(), Some("January 2027"));

    let pages = (card.build)();
    let titles: Vec<_> = pages.iter().map(|page| page.title.as_str()).collect();
    assert_eq!(titles, ["December 2026", "January 2027", "February 2027"]);

    let page = pages.get(1).ok_or("missing January")?;
    let Ok(rows) = page.rows.read();
    let first = rows.first().ok_or("missing weekdays")?;
    let labels: Vec<_> = first.cells.iter().map(|cell| cell.says.as_str()).collect();
    assert_eq!(labels, ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]);

    let week = rows.get(1).ok_or("missing first week")?;
    let marked: Vec<_> = week
      .cells
      .iter()
      .filter(|cell| cell.now == Active::Yes)
      .map(|cell| cell.says.as_str())
      .collect();
    assert_eq!(marked, ["2"]);

    Ok(())
  }
}
