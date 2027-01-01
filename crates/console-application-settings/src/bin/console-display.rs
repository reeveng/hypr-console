//! Home screen grid and saved compositor hardware preferences.
//!
//! Use `hardware` to print the portable JSON or replace it with a checked
//! document. Only `headless` can install a nonempty virtual display list.
//! Individual commands change one preference under the display file lock.

use std::process::ExitCode;

use console_application_home_screen::shape::Shape;
use console_application_settings_controls::Linux;
use console_application_settings_display::DisplaySettings;
use console_application_settings_display::display::hardware::{
  self, ADAPTIVE_SYNC, Change, HARDWARE, HDR,
};
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError, read_with};
use console_core_never::Never;
use console_core_schema::Codec;
use console_core_words::Words;
use console_operating_system_atomic_writes::LocalFiles;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-display",
  about: "home screen grid and saved compositor hardware preferences",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "grid", about = "the columns and rows, or set both")]
  Grid,
  #[words(
    word = "hardware",
    about = "show hardware JSON or replace it with JSON"
  )]
  Hardware,
  #[words(
    word = "headless",
    about = "replace hardware with JSON including virtual outputs for --headless"
  )]
  Headless,
  #[words(word = "adaptive-sync", about = "OUTPUT default|off|on")]
  Sync,
  #[words(word = "hdr", about = "OUTPUT sdr|hdr10")]
  Hdr,
  #[words(word = "mirror", about = "OUTPUT SOURCE")]
  Mirror,
  #[words(word = "extend", about = "OUTPUT, clear saved mirroring")]
  Extend,
  #[words(word = "touch", about = "DEVICE OUTPUT")]
  Touch,
  #[words(word = "disable-touch", about = "DEVICE")]
  Disable,
  #[words(
    word = "automatic-touch",
    about = "DEVICE, use the first connected output"
  )]
  Automatic,
  #[words(
    word = "add-card",
    about = "CARD, additional DRM card number from 0 to 63"
  )]
  AddCard,
  #[words(
    word = "remove-card",
    about = "CARD, stop requesting this additional card"
  )]
  RemoveCard,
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
  Hardware,
  Edit(Change),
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

enum DisplayFault {
  Hardware(std::io::Error),
  OutOfRange {
    columns: std::ops::RangeInclusive<u32>,
    rows: std::ops::RangeInclusive<u32>,
  },
}

impl std::fmt::Display for DisplayFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Hardware(fault) => write!(to, "compositor hardware preferences: {fault}"),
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
    (Asked::Hardware, []) => Ok(Request::Hardware),
    (Asked::Hardware, [_, ..]) => {
      let [text] = line.exactly(["JSON"])?;
      let value = line.validate(decoded(&HARDWARE, text, "hardware JSON"))?;
      Ok(Request::Edit(Change::Replace(value)))
    }
    (Asked::Headless, _) => {
      let [text] = line.exactly(["JSON"])?;
      let value = line.validate(decoded(&HARDWARE, text, "headless hardware JSON"))?;
      Ok(Request::Edit(Change::Headless(value)))
    }
    (Asked::Sync, _) => {
      let [output, value] = line.exactly(["OUTPUT", "SYNC"])?;
      let mode = line.validate(decoded(&ADAPTIVE_SYNC, value, "default, off or on"))?;
      Ok(Request::Edit(Change::Sync(output.clone(), mode)))
    }
    (Asked::Hdr, _) => {
      let [output, value] = line.exactly(["OUTPUT", "HDR"])?;
      let mode = line.validate(decoded(&HDR, value, "sdr or hdr10"))?;
      Ok(Request::Edit(Change::Hdr(output.clone(), mode)))
    }
    (Asked::Mirror, _) => {
      let [output, source] = line.exactly(["OUTPUT", "SOURCE"])?;
      Ok(Request::Edit(Change::Mirror(
        output.clone(),
        Some(source.clone()),
      )))
    }
    (Asked::Extend, _) => {
      let [output] = line.exactly(["OUTPUT"])?;
      Ok(Request::Edit(Change::Mirror(output.clone(), None)))
    }
    (Asked::Touch, _) => {
      let [device, output] = line.exactly(["DEVICE", "OUTPUT"])?;
      Ok(Request::Edit(Change::Route(device.clone(), output.clone())))
    }
    (Asked::Disable, _) => {
      let [device] = line.exactly(["DEVICE"])?;
      Ok(Request::Edit(Change::Disable(device.clone())))
    }
    (Asked::Automatic, _) => {
      let [device] = line.exactly(["DEVICE"])?;
      Ok(Request::Edit(Change::Automatic(device.clone())))
    }
    (Asked::AddCard, _) => {
      let [card] = line.exactly(["CARD"])?;
      Ok(Request::Edit(Change::AddCard(
        line.validate(card_number(card))?,
      )))
    }
    (Asked::RemoveCard, _) => {
      let [card] = line.exactly(["CARD"])?;
      Ok(Request::Edit(Change::RemoveCard(
        line.validate(card_number(card))?,
      )))
    }
  }
}

fn decoded<S: Codec<Encoded = str>>(
  schema: &S,
  text: &str,
  expected: &'static str,
) -> Result<S::Value, Reason> {
  schema
    .decode(text)
    .or_else(|_| Operand(expected).invalid(text))
}

fn card_number(text: &str) -> Result<u8, Reason> {
  match text.parse::<u8>() {
    Ok(card @ 0..=63) => Ok(card),
    Ok(64..) | Err(_) => Operand("DRM card number 0 to 63").invalid(text),
  }
}

fn counted(words: Counts<'_>) -> Result<Request, Reason> {
  let columns = count(words.columns, Operand("COLUMNS"))?;
  let rows = count(words.rows, Operand("ROWS"))?;

  Ok(Request::Set { columns, rows })
}

fn carry(request: Request) -> Result<Vec<String>, DisplayFault> {
  match request {
    Request::Show => shown(),
    Request::Hardware => {
      let folder = hardware::directory().map_err(DisplayFault::Hardware)?;
      let value = LocalFiles::run(hardware::read(&folder)).map_err(DisplayFault::Hardware)?;
      let text = HARDWARE.encode(&value).map_err(DisplayFault::Hardware)?;
      Ok(vec![text])
    }
    Request::Edit(change) => {
      let folder = hardware::directory().map_err(DisplayFault::Hardware)?;
      LocalFiles::run(hardware::save(&folder, change)).map_err(DisplayFault::Hardware)?;
      Ok(Vec::new())
    }
    Request::Set { columns, rows } => set(GridSize { columns, rows }),
  }
}

fn shown() -> Result<Vec<String>, DisplayFault> {
  let Ok(lines) = show();

  Ok(lines)
}

fn show() -> Result<Vec<String>, Never> {
  let Ok(shape) = Linux::grid(None);

  Ok(vec![format!("{}\t{}", shape.columns, shape.rows)])
}

fn set(grid: GridSize) -> Result<Vec<String>, DisplayFault> {
  let Ok((column_limit, row_limit)) = limits();

  match (
    column_limit.contains(&grid.columns),
    row_limit.contains(&grid.rows),
  ) {
    (true, true) => {}
    (false, _) | (_, false) => {
      return Err(DisplayFault::OutOfRange {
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
    console_application_home_screen::standing(),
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
  use console_operating_system_atomic_writes::{filesystem, read_bytes, run_shared, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  fn edit(parts: &[&str]) -> Result<Change, Box<dyn std::error::Error>> {
    let words: Vec<_> = parts.iter().map(|word| word.to_string()).collect();
    match request(&words)? {
      Request::Edit(change) => Ok(change),
      Request::Hardware | Request::Set { .. } | Request::Show => {
        Err("expected hardware change".into())
      }
    }
  }

  #[test]
  fn headless_requires_an_explicit_request() -> Result<(), Box<dyn std::error::Error>> {
    let virtuals = r#"{"version":1,"virtual_outputs":[{"width":1280,"height":720}]}"#;
    let current = hardware::Hardware::default();
    assert!(edit(&["hardware", virtuals])?.apply(&current).is_err());
    let result = edit(&["headless", virtuals])?.apply(&current)?;
    assert_eq!(result.virtual_outputs.len(), 1);
    assert!(edit(&["hardware", r#"{"version":1,"on_start":[]}"#]).is_err());
    assert!(edit(&["hdr", "eDP-1", "on"]).is_err());
    assert!(edit(&["add-card", "64"]).is_err());
    Ok(())
  }

  #[test]
  fn hardware_changes_validate_before_publication() -> Result<(), Box<dyn std::error::Error>> {
    let root = LocalTemporaryDirectories::run(private("display-preferences"))?;
    let outcome = check_save(&root);
    LocalFiles::run(filesystem::remove_folder_tree(&root))?;
    outcome
  }

  fn check_save(root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let path = root.join(hardware::FILE);
    let save = |args: &[&str]| -> Result<(), Box<dyn std::error::Error>> {
      LocalFiles::run(hardware::save(root, edit(args)?))?;
      Ok(())
    };
    save(&["add-card", "2"])?;
    save(&["adaptive-sync", "eDP-1", "on"])?;
    save(&["hdr", "card2:DP-1", "hdr10"])?;
    save(&["mirror", "card2:DP-1", "eDP-1"])?;
    save(&["touch", "Pen device", "eDP-1"])?;
    let before = LocalFiles::run(read_bytes(&path))?;
    let current = LocalFiles::run(hardware::read(root))?;
    assert_eq!(
      current.touchscreens.get("Pen device"),
      Some(&Some("eDP-1".to_owned()))
    );
    assert_eq!(current.additional_drm_cards, [2]);
    assert!(save(&["mirror", "eDP-1", "card2:DP-1"]).is_err());
    assert!(save(&["add-card", "2"]).is_err());
    let guard = LocalFiles::run(filesystem::open_nonblocking_lock_file(
      &root.join("compositor.json.lock"),
    ))?;
    run_shared(filesystem::try_lock(), &guard)?;
    assert!(save(&["disable-touch", "Pen device"]).is_err());
    drop(guard);
    assert_eq!(LocalFiles::run(read_bytes(&path))?, before);
    save(&["disable-touch", "Pen device"])?;
    assert_eq!(
      LocalFiles::run(hardware::read(root))?
        .touchscreens
        .get("Pen device"),
      Some(&None)
    );
    LocalFiles::run(whole(&path, b"incomplete"))?;
    assert!(save(&["remove-card", "2"]).is_err());
    assert_eq!(LocalFiles::run(read_bytes(&path))?, b"incomplete");
    Ok(())
  }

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
