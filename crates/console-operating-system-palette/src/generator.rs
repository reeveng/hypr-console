//! Write the checked repository palette into the Console manifest files.

use console_core_iteration::reject::*;
use console_core_atomic_writes::LocalFiles;
use console_core_color::Short;
use console_core_never::Never;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::measure::{Clears, Row, measure};
use crate::report;
use console_operating_system_palette::spend::{How, Written};
use console_operating_system_palette::terminal::Terminal;
use console_operating_system_palette::{configuration, palette, region, spend};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
  Write,
  Check,
}

#[derive(Debug)]
pub(crate) enum Unspent {
  Rootless(console_repository::NotFound),
  Undeclared(std::io::Error),
  Unparsed(toml::de::Error),
  Color(Short),
  FallsShort(String),
  Read(PathBuf, std::io::Error),
  NoRegion(PathBuf),
  Holding(PathBuf, std::io::Error),
  Writing(console_core_atomic_writes::Unwritten),
}

impl std::fmt::Display for Unspent {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unspent::Rootless(fault) => write!(to, "{fault}"),
      Unspent::Undeclared(fault) => {
        write!(to, "theme/palette.toml could not be read: {fault}")
      }
      Unspent::Unparsed(fault) => write!(to, "theme/palette.toml does not parse: {fault}"),
      Unspent::Color(fault) => write!(to, "{fault}"),
      Unspent::FallsShort(complaint) => write!(to, "{complaint}"),
      Unspent::Read(at, inner) => write!(to, "{} could not be read: {inner}", at.display()),
      Unspent::NoRegion(at) => write!(
        to,
        "{} has no single {}..{} to write into",
        at.display(),
        region::BEGIN,
        region::END
      ),
      Unspent::Holding(at, inner) => write!(to, "{} could not be made: {inner}", at.display()),
      Unspent::Writing(inner) => write!(to, "{inner}"),
    }
  }
}

impl std::error::Error for Unspent {}

impl From<console_repository::NotFound> for Unspent {
  fn from(fault: console_repository::NotFound) -> Self {
    Unspent::Rootless(fault)
  }
}

impl From<Short> for Unspent {
  fn from(fault: Short) -> Self {
    Unspent::Color(fault)
  }
}

pub(crate) fn run(doing: Effect) -> Result<ExitCode, Unspent> {
  let (root, changed) = prepared(doing)?;

  report_changes(doing, &root, &changed)
}

fn declared_configuration() -> Result<(PathBuf, configuration::Configuration), Unspent> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let declared = LocalFiles::run(console_core_atomic_writes::read_text(
    &root.join("theme/palette.toml"),
  ))
  .map_err(Unspent::Undeclared)?;
  let configuration: configuration::Configuration =
    toml::from_str(&declared).map_err(Unspent::Unparsed)?;

  Ok((root, configuration))
}

fn measured() -> Result<
  (
    PathBuf,
    configuration::Configuration,
    palette::Palette,
    Vec<Row>,
  ),
  Unspent,
> {
  let (root, configuration) = declared_configuration()?;
  let palette = palette::resolve(&configuration.color)?;
  let rows = measure(&configuration, &palette)?;
  let Ok(short) = falls_short(&rows);

  match short {
    Some(complaint) => Err(Unspent::FallsShort(complaint)),
    None => Ok((root, configuration, palette, rows)),
  }
}

fn prepared(doing: Effect) -> Result<(PathBuf, Vec<PathBuf>), Unspent> {
  let (root, configuration, palette, rows) = measured()?;
  let asked = planned(&root, &configuration, &palette, &rows)?;
  let changed = changed_paths(asked, doing)?;
  let Ok(()) = say(&configuration, &rows);

  Ok((root, changed))
}

fn planned(
  root: &Path,
  configuration: &configuration::Configuration,
  palette: &palette::Palette,
  rows: &[Row],
) -> Result<Vec<(Written, String)>, Unspent> {
  let terminal = Terminal::of(configuration, palette)?;
  let mut work = spend::everywhere(&root.join("files"), palette, &terminal)?;
  let body = report::write(configuration, palette, rows, &terminal)?;

  work.push(Written {
    path: root.join("theme/report.md"),
    how: How::Whole,
    body,
  });
  work.sort_by(|one, other| one.path.cmp(&other.path));

  work
    .into_iter()
    .map(|written| desired_contents(&written).map(|body_2| (written, body_2)))
    .collect()
}

fn rewrite(doing: Effect, written: &Written, body: &str) -> Result<PathBuf, Unspent> {
  match doing {
    Effect::Check => Ok(written.path.clone()),
    Effect::Write => write_file(&written.path, body).map(|()| written.path.clone()),
  }
}

fn changed_paths(asked: Vec<(Written, String)>, doing: Effect) -> Result<Vec<PathBuf>, Unspent> {
  asked
    .into_iter()
    .reject(|(written, body)| {
      !match console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read(&written.path),
      ) {
        Ok(held) => held != body.as_bytes(),
        Err(_unreadable) => true,
      }
    })
    .map(|(written, body)| rewrite(doing, &written, &body))
    .collect()
}

fn path_under(root: &Path, path: &Path) -> Result<String, Never> {
  Ok(match path.strip_prefix(root) {
    Ok(under) => under.display().to_string(),
    Err(_outside_the_tree) => path.display().to_string(),
  })
}

fn report_changes(doing: Effect, root: &Path, changed: &[PathBuf]) -> Result<ExitCode, Unspent> {
  let named = |path: &Path| {
    let Ok(name) = path_under(root, path);

    name
  };

  match (doing, changed) {
    (_, []) => {
      println!("  every file already says this.");

      Ok(ExitCode::SUCCESS)
    }
    (Effect::Check, paths) => {
      paths
        .iter()
        .for_each(|path| println!("  would rewrite {}", named(path)));

      Ok(ExitCode::FAILURE)
    }
    (Effect::Write, paths) => {
      paths
        .iter()
        .for_each(|path| println!("  wrote {}", named(path)));

      Ok(ExitCode::SUCCESS)
    }
  }
}

fn desired_contents(written: &Written) -> Result<String, Unspent> {
  match written.how {
    How::Whole => Ok(written.body.clone()),
    How::Region => {
      let held = console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_text(&written.path),
      )
      .map_err(|fault| Unspent::Read(written.path.clone(), fault))?;
      let Ok(spliced) = region::spliced(&held, region::Body(&written.body));

      spliced.ok_or_else(|| Unspent::NoRegion(written.path.clone()))
    }
  }
}

fn write_file(path: &Path, body: &str) -> Result<(), Unspent> {
  match path.parent() {
    Some(holding) => LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      holding,
    ))
    .map_err(|fault| Unspent::Holding(holding.to_path_buf(), fault))?,
    None => {}
  }

  LocalFiles::run(console_core_atomic_writes::whole(path, body.as_bytes()))
    .map_err(Unspent::Writing)
}

fn falls_short(rows: &[Row]) -> Result<Option<String>, Never> {
  let short: Vec<&Row> = rows
    .iter()
    .reject(|row| row.short() != Ok(Clears::Short))
    .collect();

  match short.as_slice() {
        [] => Ok(None),
        short_2 => Ok(Some(
            short_2
                .iter()
                .map(|row| {
                    let Ok(asked) = report::ratio(row.asked);

                    let Ok(lightness_contrast) = report::asked_lightness_contrast(row.asked_lightness_contrast);

                    format!(
                        "  {} on {}: asked {asked}:1 and {lightness_contrast}, got {:.2}:1 and Contrast {:.1} ({})",
                        row.front, row.back, row.got.0, row.got_lightness_contrast.0, row.where_
                    )
                })
                .chain(["the palette does not clear what it declares; nothing written".to_string()])
                .collect::<Vec<_>>()
                .join("\n"),
        )),
    }
}

fn closest_row(rows: &[Row]) -> Result<Option<&Row>, Never> {
  Ok(rows.iter().min_by(|one, other| {
    let Ok(one_2) = one.room();
    let Ok(other_2) = other.room();

    one_2.total_cmp(&other_2)
  }))
}

fn say(configuration: &configuration::Configuration, rows: &[Row]) -> Result<(), Never> {
  let Ok(worst) = closest_row(rows);

  match worst {
    Some(worst_2) => say_closest(configuration, rows, worst_2),
    None => {
      println!("nothing to measure: this palette declares no pairing");

      Ok(())
    }
  }
}

fn say_closest(
  configuration: &configuration::Configuration,
  rows: &[Row],
  worst: &Row,
) -> Result<(), Never> {
  println!(
    "{}: {} colors, {} pairings, all clearing both measures.",
    configuration.metadata.name,
    configuration.color.len(),
    rows.len()
  );
  let asked = report::ratio(worst.asked)?;
  let grade = worst.grade()?;

  println!(
    "  the closest ratio is {} on {}, asked for {asked}:1 and reaching {:.2}:1 ({grade}).",
    worst.front, worst.back, worst.got.0
  );

  say_contrast(rows)
}

fn tightest_contrast(rows: &[Row]) -> Result<Option<&Row>, Never> {
  Ok(
    rows
      .iter()
      .reject(|row| !(row.asked_lightness_contrast.0 > 0.0))
      .min_by(|one, other| {
        let Ok(one_3) = one.room_lightness_contrast();
        let Ok(other_3) = other.room_lightness_contrast();

        one_3.total_cmp(&other_3)
      }),
  )
}

fn say_contrast(rows: &[Row]) -> Result<(), Never> {
  let Ok(tightest) = tightest_contrast(rows);

  match tightest {
    Some(tightest_2) => {
      let asked_2 = report::asked_lightness_contrast(tightest_2.asked_lightness_contrast)?;
      let grade_2 = tightest_2.grade_lightness_contrast()?;

      println!(
        "  the closest Contrast is {} on {}, asked for {asked} and reaching {:.1} ({grade}).",
        tightest_2.front,
        tightest_2.back,
        tightest_2.got_lightness_contrast.0,
        grade = grade_2,
        asked = asked_2
      );

      Ok(())
    }
    None => Ok(()),
  }
}
