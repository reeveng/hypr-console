//! The home screen grid.
//!
//!     console-display grid
//!     console-display grid COLUMNS ROWS
//!
//! Brightness and the picture stay with their own commands. This is the grid
//! the Display tab saves, in the same columns and rows.

use std::process::ExitCode;

use console_application_settings_controls::Linux;
use console_application_settings_display::DisplaySettings;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError, read_with};
use console_core_never::Never;
use console_core_words::Words;
use console_home_screen::shape::Shape;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-display",
  about: "the home screen grid",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "grid", about = "the columns and rows, or set both")]
  Grid,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

enum Request {
  Show,
  Set { columns: u32, rows: u32 },
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &COMMAND, request, carry);

  code
}

struct Counts<'a> {
  columns: &'a str,
  rows: &'a str,
}

struct GridSize {
  columns: u32,
  rows: u32,
}

enum GridFault {
  OutOfRange {
    columns: std::ops::RangeInclusive<u32>,
    rows: std::ops::RangeInclusive<u32>,
  },
}

impl std::fmt::Display for GridFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::OutOfRange { columns, rows } => write!(
        to,
        "this screen takes {} to {} columns and {} to {} rows",
        columns.start(),
        columns.end(),
        rows.start(),
        rows.end()
      ),
    }
  }
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = read_with::<Asked, String>(&COMMAND, words)?;
  let asked = line.require_subcommand()?;
  let Ok(operands) = line.operands();

  match (asked, operands) {
    (Asked::Grid, []) => Ok(Request::Show),
    (Asked::Grid, [_, ..]) => {
      let [columns, rows] = line.exactly(["COLUMNS", "ROWS"])?;

      line.validate(counted(Counts { columns, rows }))
    }
  }
}

fn counted(words: Counts<'_>) -> Result<Request, Reason> {
  let columns = count(words.columns, Operand("COLUMNS"))?;
  let rows = count(words.rows, Operand("ROWS"))?;

  Ok(Request::Set { columns, rows })
}

fn carry(request: Request) -> Result<Vec<String>, GridFault> {
  match request {
    Request::Show => shown(),
    Request::Set { columns, rows } => set(GridSize { columns, rows }),
  }
}

fn shown() -> Result<Vec<String>, GridFault> {
  let Ok(lines) = show();

  Ok(lines)
}

fn show() -> Result<Vec<String>, Never> {
  let Ok(shape) = Linux::grid(None);

  Ok(vec![format!("{}\t{}", shape.columns, shape.rows)])
}

fn set(grid: GridSize) -> Result<Vec<String>, GridFault> {
  let Ok((column_limit, row_limit)) = limits();

  match (
    column_limit.contains(&grid.columns),
    row_limit.contains(&grid.rows),
  ) {
    (true, true) => {}
    (false, _) | (_, false) => {
      return Err(GridFault::OutOfRange {
        columns: column_limit,
        rows: row_limit,
      });
    }
  }

  let Ok(()) = Linux::set_grid(Shape {
    columns: grid.columns,
    rows: grid.rows,
  });

  shown()
}

fn limits() -> Result<(std::ops::RangeInclusive<u32>, std::ops::RangeInclusive<u32>), Never> {
  let standing = console_compositor::Effect::run(
    console_home_screen::standing(),
    &mut console_compositor::LocalCompositor::default(),
  );

  Ok(match standing {
    Ok(shape) => {
      let Ok(columns) = Shape::columns_for(shape);
      let Ok(rows) = Shape::rows_for(shape);

      (columns, rows)
    }
    Err(_no_screen) => (Shape::COLUMNS, Shape::ROWS),
  })
}

fn count(said: &str, named: Operand) -> Result<u32, Reason> {
  match said.parse() {
    Ok(count) => Ok(count),
    Err(_not_a_number) => named.invalid(said),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn grid_takes_both_counts_or_neither() -> Result<(), ValidationError> {
    let shown = request(&["grid".to_string()])?;

    assert!(matches!(shown, Request::Show));

    let set = request(&["grid".to_string(), "5".to_string(), "3".to_string()])?;

    assert!(matches!(
      set,
      Request::Set {
        columns: 5,
        rows: 3
      }
    ));
    let incomplete = request(&["grid".to_string(), "5".to_string()]);
    assert_eq!(
      incomplete.map(drop).map_err(|fault| fault.reason),
      Err(console_core_arguments::Reason::MissingOperands(vec![
        "ROWS"
      ]))
    );

    Ok(())
  }
}
