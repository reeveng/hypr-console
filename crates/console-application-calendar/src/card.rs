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

use std::sync::mpsc::{self, Receiver, TryRecvError, TrySendError};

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
  Months::default().open()
}

pub fn card_with(source: impl Source + Clone + Send + Sync + 'static) -> Result<Card, Never> {
  Months::default().open_with(source)
}

#[doc = "Only the host retains the three localized grids surrounding today's"]
#[doc = "month. Each opening asks for today's date and creates fresh pages."]
#[derive(Default)]
pub struct Months(GridCache);

#[derive(Default)]
enum GridCache {
  #[default]
  Empty,
  Drawing(Receiver<Grids>),
}

#[derive(Default)]
struct Grids(Vec<(Month, Grid)>);

impl Months {
  pub fn open(&mut self) -> Result<Card, Never> {
    let Ok(calendar) = console_operating_system::calendar::local();

    match calendar {
      Some(source) => self.open_with(crate::local::LocalCalendar(source)),
      None => unavailable(),
    }
  }

  #[doc = "Build adjacent months on the drawing worker and reuse only a completed set of grids."]
  fn open_with(
    &mut self,
    source: impl Source + Clone + Send + Sync + 'static,
  ) -> Result<Card, Never> {
    let Ok(now) = today(&source);
    let at = match now {
      Some(day) => {
        let Ok(month) = day.month();
        month
      }
      None => return unavailable(),
    };
    let Ok(mut grids) = self.grids_around(at);
    let Ok(opening) = grids.page(at, now, &source);
    let current = match opening {
      Some(page) => page,
      None => return unavailable(),
    };
    self.build_card(at, current, grids, source)
  }

  fn grids_around(&mut self, at: Month) -> Result<Grids, Never> {
    let Ok(before) = at.before();
    let Ok(after) = at.after();
    let mut grids = match std::mem::take(&mut self.0) {
      GridCache::Empty => Grids::default(),
      GridCache::Drawing(receiver) => match receiver.try_recv() {
        Ok(completed) => completed,
        Err(TryRecvError::Disconnected | TryRecvError::Empty) => Grids::default(),
      },
    };

    grids
      .0
      .retain(|(month, _)| [before, at, after].contains(month));
    Ok(grids)
  }

  fn build_card(
    &mut self,
    at: Month,
    current: Page,
    mut grids: Grids,
    source: impl Source + Clone + Send + Sync + 'static,
  ) -> Result<Card, Never> {
    let title = current.title.clone();
    let (save, finished) = mpsc::sync_channel(1);
    self.0 = GridCache::Drawing(finished);
    let Ok(card) = Card::new(move || {
      let Ok(previous) = grids.adjacent(at, Neighbor::Before, &source);
      let Ok(next) = grids.adjacent(at, Neighbor::After, &source);

      match save.try_send(grids) {
        Ok(()) => {}
        Err(TrySendError::Disconnected(unused) | TrySendError::Full(unused)) => drop(unused),
      }

      previous.into_iter().chain([current]).chain(next).collect()
    });
    card.opening_at(Some(&title))
  }
}

impl Grids {
  fn adjacent(
    &mut self,
    at: Month,
    direction: Neighbor,
    source: &(impl Source + Clone + Send + Sync + 'static),
  ) -> Result<Option<Page>, Never> {
    let Ok(month) = match direction {
      Neighbor::Before => at.before(),
      Neighbor::After => at.after(),
    };

    match (matches!((month.year, month != at), (1.., true))).then_some(month) {
      Some(available) => self.page(available, None, source),
      None => Ok(None),
    }
  }

  fn page(
    &mut self,
    at: Month,
    opening_day: Option<Day>,
    source: &(impl Source + Clone + Send + Sync + 'static),
  ) -> Result<Option<Page>, Never> {
    let grid = match self.0.iter().find(|(month, _)| *month == at) {
      Some((_, grid)) => grid.clone(),
      None => match source.grid(at) {
        Ok(grid) => {
          self.0.push((at, grid.clone()));
          grid
        }
        Err(fault) => {
          console_core_logging::warn!(
            "Calendar could not load {}-{}: {fault}",
            at.year,
            at.month
          );
          return Ok(None);
        }
      },
    };
    let Ok(page) = tab(at, grid, opening_day, source.clone());
    Ok(Some(page))
  }
}

fn unavailable() -> Result<Card, Never> {
  Card::new(|| {
    let Ok(page) = Page::new(NO_DAY, Rows::Fixed(Vec::new()));
    vec![page]
  })
}

fn tab(
  at: Month,
  grid: Grid,
  opening_day: Option<Day>,
  source: impl Source + Clone + Send + Sync + 'static,
) -> Result<Page, Never> {
  let title = grid.said.clone();
  let initial = opening_day.map(|day| {
    let Ok(current) = rows(&grid, at, Some(day));
    current
  });
  let clock = source.clone();
  let compute = move || {
    let Ok(now) = today(&clock);
    let Ok(rows) = rows(&grid, at, now);

    rows
  };
  let Ok(rows) = Rows::computed(compute.clone());
  let Ok(page) = Page::new(&title, rows);
  let Ok(preview) = match initial {
    Some(current) => page.meanwhile(move || current.clone()),
    None => page.meanwhile(compute),
  };

  preview.with_neighbors(move |direction| Grids::default().adjacent(at, direction, &source))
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
  use console_core_iteration::reject::*;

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

  #[derive(Clone, Copy)]
  struct NextDay;

  impl Source for NextDay {
    type Error = &'static str;

    fn today(&self) -> Result<Day, Self::Error> {
      Ok(Day {
        year: 2027,
        month: 1,
        day: 1,
      })
    }

    fn grid(&self, _at: Month) -> Result<Grid, Self::Error> {
      Err("all three grids should already be available")
    }
  }

  #[test]
  fn reopening_reuses_the_three_grids_but_highlights_the_new_day()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut months = Months::default();
    let Ok(first) = months.open_with(January);
    drop((first.build)());
    let Ok(second) = months.open_with(NextDay);
    let pages = (second.build)();
    assert_eq!(pages.len(), 3);
    let preview = pages
      .get(1)
      .and_then(|current| current.meanwhile.as_ref())
      .ok_or("missing preview")?;
    let shown = preview();
    let marked: Vec<_> = shown
      .iter()
      .flat_map(|row| row.cells.iter())
      .reject(|cell| cell.now != Active::Yes)
      .map(|cell| cell.says.as_str())
      .collect();
    assert_eq!(marked, ["1"]);
    Ok(())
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
      .reject(|cell| cell.now != Active::Yes)
      .map(|cell| cell.says.as_str())
      .collect();
    assert_eq!(marked, ["2"]);

    Ok(())
  }
}
