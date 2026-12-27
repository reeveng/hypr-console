//! Write the wallpapers.
//!
//!     wallpaper-render                    render what the table names and this has not
//!     wallpaper-render --again            render all of them, whether or not they are here
//!     wallpaper-render --dropped          render what is in Pictures/Wallpapers
//!     wallpaper-render --take PATH...     render these, whatever and wherever they are
//!     wallpaper-render --into DIR         write them somewhere else
//!     wallpaper-render --cube GRADE PATH  one grade as a cube, to look at
//!     wallpaper-render --try SRC GRADE TO render one source, to look at
//!
//! A GRADE is four numbers: keep,pull,floor,ceiling.
//!
//! The pictures the machine comes with are named in `theme/sky.toml` and
//! fetched, because they are someone else's work and this repository is
//! source. Hers are whatever she has put in `Pictures/Wallpapers`, and they go
//! somewhere an update cannot replace them.

use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Reason, Takes, ValidationError,
};
use console_core_atomic_writes::LocalFiles;
use console_core_geometry::Size;
use console_core_internal_programs::{WALLPAPER_DROPPED, WALLPAPER_TAKE};
use console_core_never::Never;
use console_core_number_conversion::Float;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_screen::{CONFIGURATION, Screen};
use console_wallpaper::choose::{Picture, Set};
use console_wallpaper::grade::{Grade, Ramp, cube};
use console_wallpaper::palette;
use console_wallpaper::render::{self, Stir};
use console_wallpaper::units::Fraction;
use console_wallpaper::{Unpainted, place, source};

const SIDE: u32 = 33;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Again {
  Yes,
  No,
}

enum Action {
  Set {
    again: Again,
  },
  Take(Vec<PathBuf>),
  Dropped,
  Cube {
    how: String,
    into: PathBuf,
  },
  Try {
    source: PathBuf,
    how: String,
    into: PathBuf,
  },
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) =
    console_core_arguments::run_main(&COMMAND, &words, asked, |(effect, into)| run(effect, into));

  code
}

#[derive(Debug)]
enum InvalidGrade {
  NotANumber(String),
  NotAGrade,
}

impl std::fmt::Display for InvalidGrade {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      InvalidGrade::NotANumber(word) => write!(to, "{word} is not a number"),
      InvalidGrade::NotAGrade => write!(to, "a grade is four numbers: keep,pull,floor,ceiling"),
    }
  }
}

#[derive(Debug)]
enum Unrendered {
  NoOnes,
  Read(PathBuf, std::io::Error),
  Painting(Unpainted),
  Theme(console_core_color::palette::WearingError),
  Undeclared(console_screen::Undeclared),
  Grade(InvalidGrade),
  Holding(PathBuf, std::io::Error),
  Unwritten(console_core_atomic_writes::Unwritten),
  Untabled(toml::de::Error),
  NoCache,
  BadName(String),
  NotTheOne(String, String),
  SomeLeft(Vec<String>),
}

impl std::fmt::Display for Unrendered {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unrendered::NoOnes => write!(to, "this machine will not say whose it is"),
      Unrendered::Read(at, fault) => {
        write!(to, "{} could not be read: {fault}", at.display())
      }
      Unrendered::Painting(fault) => write!(to, "{fault}"),
      Unrendered::Theme(fault) => write!(to, "{fault}"),
      Unrendered::Undeclared(reason) => write!(to, "{reason}"),
      Unrendered::Grade(fault) => write!(to, "{fault}"),
      Unrendered::Holding(at, reason) => {
        write!(to, "{} could not be made: {reason}", at.display())
      }
      Unrendered::Unwritten(reason) => write!(to, "{reason}"),
      Unrendered::Untabled(reason) => write!(to, "the table does not parse: {reason}"),
      Unrendered::BadName(named) => write!(to, "{named:?} is not a single wallpaper file name"),
      Unrendered::NoCache => write!(
        to,
        "nothing says where a cache is, so there is nowhere to keep what is fetched"
      ),
      Unrendered::NotTheOne(wanted, found) => write!(
        to,
        "the source is not the one written down.\n    wanted {wanted}\n    found  {found}\n\
               Look at it, and if it is right put the new sum in theme/sky.toml."
      ),
      Unrendered::SomeLeft(left) => {
        write!(to, "what could not be rendered:\n{}", left.join("\n"))
      }
    }
  }
}

impl std::error::Error for Unrendered {}

impl From<Unpainted> for Unrendered {
  fn from(fault: Unpainted) -> Self {
    Unrendered::Painting(fault)
  }
}

impl From<console_screen::Undeclared> for Unrendered {
  fn from(fault: console_screen::Undeclared) -> Self {
    Unrendered::Undeclared(fault)
  }
}

const AGAIN: Flag = Flag {
  spelling: "--again",
  takes: Takes::None,
  about: "render all of them, whether or not they are here",
};

const INTO: Flag = Flag {
  spelling: "--into",
  takes: Takes::Value("DIR"),
  about: "write them somewhere else",
};

const CUBE: Flag = Flag {
  spelling: "--cube",
  takes: Takes::None,
  about: "one GRADE as a cube at PATH, to look at; a grade is four numbers, keep,pull,floor,ceiling",
};

const TRY: Flag = Flag {
  spelling: "--try",
  takes: Takes::None,
  about: "render one SOURCE in one GRADE to TO, to look at",
};

const COMMAND: Command = Command {
  name: "wallpaper-render",
  about: "render what the table names and this has not",
  flags: &[AGAIN, WALLPAPER_DROPPED, WALLPAPER_TAKE, INTO, CUBE, TRY],
  operands: Operands::Any("PATH"),
};

fn asked(words: &[String]) -> Result<(Action, Option<PathBuf>), ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(into) = line.value(INTO);
  let chosen = chosen(&line)?;
  let effect = match chosen {
    None => bare(&line, Action::Set { again: Again::No }),
    Some(flag) => action_for(&line, flag),
  }?;

  Ok((effect, into.map(PathBuf::from)))
}

fn action_for(
  line: &CommandLine<NoSubcommand>,
  chosen: Flag,
) -> Result<Action, ValidationError> {
  match chosen {
    AGAIN => bare(line, Action::Set { again: Again::Yes }),
    WALLPAPER_DROPPED => bare(line, Action::Dropped),
    WALLPAPER_TAKE => take_action(line),
    CUBE => cube_fields(line),
    _ => try_fields(line),
  }
}

fn take_action(line: &CommandLine<NoSubcommand>) -> Result<Action, ValidationError> {
  let paths = taken(line)?;

  Ok(Action::Take(paths))
}

fn bare(line: &CommandLine<NoSubcommand>, action: Action) -> Result<Action, ValidationError> {
  let [] = line.exactly([])?;

  Ok(action)
}

fn cube_fields(line: &CommandLine<NoSubcommand>) -> Result<Action, ValidationError> {
  let [how, at] = line.exactly(["GRADE", "PATH"])?;

  Ok(Action::Cube {
    how: how.clone(),
    into: PathBuf::from(at),
  })
}

fn try_fields(line: &CommandLine<NoSubcommand>) -> Result<Action, ValidationError> {
  let [from, how, at] = line.exactly(["SOURCE", "GRADE", "TO"])?;

  Ok(Action::Try {
    source: PathBuf::from(from),
    how: how.clone(),
    into: PathBuf::from(at),
  })
}

fn chosen(line: &CommandLine<NoSubcommand>) -> Result<Option<Flag>, ValidationError> {
  match line.one_of(&[AGAIN, WALLPAPER_DROPPED, WALLPAPER_TAKE, CUBE, TRY]) {
    Ok(flag) => Ok(Some(flag)),
    Err(ValidationError {
      reason: Reason::MissingFlag(_),
      ..
    }) => Ok(None),
    Err(refusal) => Err(refusal),
  }
}

fn taken(line: &CommandLine<NoSubcommand>) -> Result<Vec<PathBuf>, ValidationError> {
  let Ok(operands) = line.operands();

  match operands.len() {
    0 => {
      let Ok(refusal) = line.refusal(Reason::MissingOperands(vec!["PATH"]));

      Err(refusal)
    }
    1.. => Ok(operands.iter().map(PathBuf::from).collect()),
  }
}

fn run(effect: Action, into: Option<PathBuf>) -> Result<(), Unrendered> {
  match effect {
    Action::Cube { how, into: into_2 } => cube_run(&how, &into_2),
    Action::Try {
      source,
      how,
      into: into_3,
    } => try_run(&source, &how, &into_3),
    Action::Set { again } => press_set(again, into),
    Action::Take(paths) => press_hers(&paths, into),
    Action::Dropped => drop_run(into),
  }
}

fn cube_run(how: &str, into: &Path) -> Result<(), Unrendered> {
  let ramp = read_ramp()?;
  let grade = read_grade(how)?;

  write_cube(&ramp, &grade, into)
}

fn try_run(source: &Path, how: &str, into: &Path) -> Result<(), Unrendered> {
  let grade = read_grade(how)?;

  press_one(source, &grade, into)
}

fn drop_run(into: Option<PathBuf>) -> Result<(), Unrendered> {
  let at = dropped_dir()?;
  let found = dropped_files(&at)?;

  match found.len() {
    0 => {
      println!("there is nothing in {}", at.display());

      Ok(())
    }
    1.. => press_hers(&found, into),
  }
}

fn dropped_dir() -> Result<PathBuf, Unrendered> {
  let Ok(dropped) = place::LocalPlaces::run(place::dropped());

  dropped.ok_or(Unrendered::NoOnes)
}

fn dropped_files(at: &Path) -> Result<Vec<PathBuf>, Unrendered> {
  let reading = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(at),
  )
  .map_err(|fault| Unrendered::Read(at.to_path_buf(), fault))?;
  let mut found = Vec::new();

  for entry in reading {
    let path = dropped_file(at, entry)?;

    match path {
      Some(path_2) => found.push(path_2),
      None => {}
    }
  }

  found.sort();

  Ok(found)
}

fn dropped_file(
  at: &Path,
  found: std::io::Result<console_core_atomic_writes::filesystem::DirectoryEntry>,
) -> Result<Option<PathBuf>, Unrendered> {
  let entry = found.map_err(|fault| Unrendered::Read(at.to_path_buf(), fault))?;
  let path = entry.path();
  let Ok(status) = place::LocalFiles::run(place::file_status(&path));

  Ok(match status {
    place::FileStatus::File => Some(path),
    place::FileStatus::Other => None,
  })
}

enum SourceFile {
  Theme,
  Screen,
  Sky,
}

fn read(named: SourceFile) -> Result<String, Unrendered> {
  let Ok(tree) = place::LocalFiles::run(place::tree());
  let at = match named {
    SourceFile::Theme => tree.join("theme/report.md"),
    SourceFile::Screen => tree.join(CONFIGURATION),
    SourceFile::Sky => tree.join("theme/sky.toml"),
  };

  LocalFiles::run(console_core_atomic_writes::read_text(&at))
    .map_err(|fault| Unrendered::Read(at, fault))
}

fn read_ramp() -> Result<Ramp, Unrendered> {
  let report = read(SourceFile::Theme)?;
  let colors = palette::read(&report)?;
  let base = colors
    .iter()
    .map(|(name, color)| format!("{name}={color}"))
    .collect::<Vec<_>>()
    .join("\n");
  let Ok(settings) =
    console_operating_system_palette::LocalPalette::run(console_palette::current_settings());
  let worn = match console_core_color::palette::with_theme(&base, &settings) {
    Ok(worn) => worn,
    Err(fault) => return Err(Unrendered::Theme(fault)),
  };

  Ramp::read(&|name| worn.get(name).cloned()).map_err(Unrendered::Painting)
}

fn theme_said() -> Result<String, Unrendered> {
  let Ok(settings) =
    console_operating_system_palette::LocalPalette::run(console_palette::current_settings());
  let Ok(written) = settings.serialize();

  Ok(written)
}

fn worn_again(again: Again, into: &Path) -> Result<Again, Unrendered> {
  match again {
    Again::Yes => Ok(Again::Yes),
    Again::No => theme_changed(into),
  }
}

fn theme_changed(into: &Path) -> Result<Again, Unrendered> {
  let stamp = into.join(".theme");
  let current = theme_said()?;
  let held = LocalFiles::run(console_core_atomic_writes::read_text(&stamp));

  compared(stamp, &current, held)
}

fn compared(
  stamp: PathBuf,
  current: &str,
  held: std::io::Result<String>,
) -> Result<Again, Unrendered> {
  match held {
    Ok(said) => Ok(match said.as_str().cmp(current) {
      std::cmp::Ordering::Equal => Again::No,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Again::Yes,
    }),
    Err(fault) => missing_theme(stamp, fault),
  }
}

fn missing_theme(stamp: PathBuf, fault: std::io::Error) -> Result<Again, Unrendered> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => Ok(Again::Yes),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Unrendered::Read(stamp, fault)),
  }
}

fn stamp_theme(into: &Path) -> Result<(), Unrendered> {
  let stamp = into.join(".theme");
  let current = theme_said()?;

  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(into))
    .map_err(|fault| Unrendered::Holding(into.to_path_buf(), fault))?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &stamp,
    current.as_bytes(),
  ))
  .map_err(Unrendered::Unwritten)
}

fn read_grade(how: &str) -> Result<Grade, Unrendered> {
  let numbers: Vec<f64> = how
    .split(',')
    .map(|word| {
      word
        .trim()
        .parse()
        .map_err(|_| Unrendered::Grade(InvalidGrade::NotANumber(word.to_string())))
    })
    .collect::<Result<_, _>>()?;

  match numbers.as_slice() {
    [keep, pull, floor, ceiling] => Ok(Grade {
      keep: Fraction(*keep),
      pull: Fraction(*pull),
      floor: Fraction(*floor),
      ceiling: Fraction(*ceiling),
    }),
    _ => Err(Unrendered::Grade(InvalidGrade::NotAGrade)),
  }
}

fn write_cube(ramp: &Ramp, how: &Grade, into: &Path) -> Result<(), Unrendered> {
  match into.parent() {
    Some(holding) => {
      LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
        holding,
      ))
      .map_err(|fault| Unrendered::Holding(holding.to_path_buf(), fault))?;
    }
    None => {}
  }

  let Ok(written) = cube(ramp, how, SIDE);

  LocalFiles::run(console_core_atomic_writes::whole(into, written.as_bytes()))
    .map_err(Unrendered::Unwritten)
}

fn screen() -> Result<Screen, Unrendered> {
  let configuration = read(SourceFile::Screen)?;

  Screen::read(&configuration).map_err(Unrendered::Undeclared)
}

fn write_one(
  source: &Path,
  grade: &Grade,
  stir: &Stir,
  size: Size<u32>,
  into: &Path,
) -> Result<render::Rendered, Unrendered> {
  prepare_holding(into)?;
  let cube = cube_beside(into)?;
  let rendered = paint_cube(source, grade, stir, size, &cube)?;
  store_pictures(into, &rendered)?;

  Ok(rendered)
}

fn prepare_holding(into: &Path) -> Result<(), Unrendered> {
  match into.parent() {
    Some(holding) => {
      LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
        holding,
      ))
      .map_err(|fault| Unrendered::Holding(holding.to_path_buf(), fault))?;

      Ok(())
    }
    None => Ok(()),
  }
}

fn cube_beside(into: &Path) -> Result<PathBuf, Unrendered> {
  let Ok(spare) = LocalFiles::run(console_core_atomic_writes::beside(
    &into.with_extension("cube"),
  ));

  Ok(spare.with_added_extension("cube"))
}

fn paint_cube(
  source: &Path,
  grade: &Grade,
  stir: &Stir,
  size: Size<u32>,
  cube: &Path,
) -> Result<render::Rendered, Unrendered> {
  let ramp = read_ramp()?;
  write_cube(&ramp, grade, cube)?;
  let rendered = render::render(source, cube, size, stir);
  let Ok(()) = forget_cube(cube);

  rendered.map_err(Unrendered::from)
}

fn forget_cube(cube: &Path) -> Result<(), Never> {
  match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(cube),
  ) {
    Ok(()) => Ok(()),
    Err(fault) => {
      eprintln!("wallpaper-render: cleaning up {}: {fault}", cube.display());

      Ok(())
    }
  }
}

fn store_pictures(into: &Path, rendered: &render::Rendered) -> Result<(), Unrendered> {
  LocalFiles::run(console_core_atomic_writes::whole(
    &into.with_extension("webp"),
    &rendered.animation,
  ))
  .map_err(Unrendered::Unwritten)?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &into.with_extension("still.webp"),
    &rendered.still,
  ))
  .map_err(Unrendered::Unwritten)?;

  Ok(())
}

fn say(name: &str, rendered: &render::Rendered) -> Result<(), Never> {
  let (from, to) = rendered.slice;
  let Ok(wide) = rendered.animation.len().float();

  println!(
    "  {name}: frames {from} to {to}, {:.0}% of the picture moves, {:.0} KiB.",
    rendered.largest.0 * 100.0,
    wide / 1024.0
  );

  Ok(())
}

fn press_set(again: Again, into: Option<PathBuf>) -> Result<(), Unrendered> {
  let table = sky_table()?;
  let Ok(into_3) = came_with(into);
  let once = worn_again(again, &into_3)?;
  let size = screen_size()?;
  let Ok(()) = announce(&table, size);
  let left = render_pictures(&table, once, size, &into_3)?;

  finish_set(&into_3, left)
}

fn sky_table() -> Result<Set, Unrendered> {
  let written = read(SourceFile::Sky)?;

  toml::from_str(&written).map_err(Unrendered::Untabled)
}

fn screen_size() -> Result<Size<u32>, Unrendered> {
  let asked = screen()?;
  let Ok(size) = asked.pixels();

  Ok(size)
}

fn announce(table: &Set, size: Size<u32>) -> Result<(), Never> {
  println!(
    "{} pictures, at {}x{}.",
    table.pictures.len(),
    size.width,
    size.height
  );

  Ok(())
}

fn came_with(into: Option<PathBuf>) -> Result<PathBuf, Never> {
  Ok(match into {
    Some(into_2) => into_2,
    None => PathBuf::from(place::CAME_WITH),
  })
}

fn finish_set(into: &Path, left: Vec<String>) -> Result<(), Unrendered> {
  match left.len() {
    0 => stamp_theme(into),
    1.. => Err(Unrendered::SomeLeft(left)),
  }
}

fn render_pictures(
  table: &Set,
  once: Again,
  size: Size<u32>,
  into: &Path,
) -> Result<Vec<String>, Unrendered> {
  let mut left = Vec::new();

  for picture in &table.pictures {
    let fault = press_picture(picture, &table.stir, once, size, into)?;

    match fault {
      Some(line) => left.push(line),
      None => {}
    }
  }

  Ok(left)
}

fn press_picture(
  picture: &Picture,
  stir: &Stir,
  once: Again,
  size: Size<u32>,
  into: &Path,
) -> Result<Option<String>, Unrendered> {
  let name = place::Name::new(&picture.name)
    .map_err(|_bad_name| Unrendered::BadName(picture.name.clone()))?;
  let at = into.join(name);
  let Ok(existing) = place::LocalFiles::run(place::file_status(&at.with_extension("webp")));

  match (once, existing) {
    (Again::No, place::FileStatus::File) => return Ok(None),
    (Again::No, place::FileStatus::Other) | (Again::Yes, _) => {}
  }

  match press_named(picture, stir, size, &at) {
    Ok(done) => {
      let Ok(()) = say(&picture.name, &done);

      Ok(None)
    }
    Err(fault) => Ok(Some(format!("  {}: {fault}", picture.name))),
  }
}

fn press_named(
  picture: &Picture,
  stir: &Stir,
  size: Size<u32>,
  at: &Path,
) -> Result<render::Rendered, Unrendered> {
  let kept = cache_dir()?;
  let held = held_source(picture, &kept)?;
  let Ok(grade) = picture_grade(picture);

  write_one(&held, &grade, stir, size, at)
}

fn cache_dir() -> Result<PathBuf, Unrendered> {
  let Ok(kept) = place::LocalPlaces::run(source::cache_path());

  match kept {
    Some(kept_2) => Ok(kept_2),
    None => Err(Unrendered::NoCache),
  }
}

fn held_source(picture: &Picture, kept: &Path) -> Result<PathBuf, Unrendered> {
  let name = place::Name::new(&picture.name)
    .map_err(|_bad_name| Unrendered::BadName(picture.name.clone()))?;
  let held = kept.join(name);
  let got = source::LocalSources::run(source::get(
    source::Source {
      from: &picture.from,
      wanted: &picture.sha256,
    },
    &held,
  ))?;

  fetched(got, held)
}

fn fetched(got: source::NameRequestResult, held: PathBuf) -> Result<PathBuf, Unrendered> {
  match got {
    source::NameRequestResult::Replaced { wanted, found } => {
      Err(Unrendered::NotTheOne(wanted, found))
    }
    source::NameRequestResult::Fetched | source::NameRequestResult::Cached => Ok(held),
  }
}

fn picture_grade(picture: &Picture) -> Result<Grade, Never> {
  Ok(match picture.grade {
    Some(grade) => grade,
    None => Grade::default(),
  })
}

fn press_hers(paths: &[PathBuf], into: Option<PathBuf>) -> Result<(), Unrendered> {
  let into_2 = hers_directory(into)?;
  let asked = screen()?;
  let Ok(size) = asked.pixels();
  let left = render_paths(paths, &into_2, size)?;

  match left.len() {
    0 => Ok(()),
    1.. => Err(Unrendered::SomeLeft(left)),
  }
}

fn hers_directory(into: Option<PathBuf>) -> Result<PathBuf, Unrendered> {
  match into {
    Some(at) => Ok(at),
    None => {
      let Ok(hers) = place::LocalPlaces::run(place::user());

      hers.ok_or(Unrendered::NoOnes)
    }
  }
}

fn render_paths(
  paths: &[PathBuf],
  into: &Path,
  size: Size<u32>,
) -> Result<Vec<String>, Unrendered> {
  let mut left = Vec::new();
  let stir = Stir::default();
  let grade = Grade::default();

  for path in paths {
    let line = one_path(path, into, size, &stir, &grade)?;

    match line {
      Some(text) => left.push(text),
      None => {}
    }
  }

  Ok(left)
}

struct PaintJob<'a> {
  path: &'a Path,
  into: &'a Path,
  size: Size<u32>,
  stir: &'a Stir,
  grade: &'a Grade,
}

fn one_path(
  path: &Path,
  into: &Path,
  size: Size<u32>,
  stir: &Stir,
  grade: &Grade,
) -> Result<Option<String>, Unrendered> {
  let name = match path.file_stem().and_then(|stem| stem.to_str()) {
    Some(name) => name,
    None => return Ok(Some(format!("  {}: that is not a name", path.display()))),
  };

  paint_named(
    name,
    PaintJob {
      path,
      into,
      size,
      stir,
      grade,
    },
  )
}

fn paint_named(name: &str, job: PaintJob<'_>) -> Result<Option<String>, Unrendered> {
  let checked = match place::Name::new(name) {
    Ok(checked) => checked,
    Err(invalid) => return Ok(Some(format!("  {}: {invalid}", job.path.display()))),
  };
  let destination = job.into.join(checked);

  written(
    name,
    write_one(job.path, job.grade, job.stir, job.size, &destination),
  )
}

fn written(
  name: &str,
  rendered: Result<render::Rendered, Unrendered>,
) -> Result<Option<String>, Unrendered> {
  match rendered {
    Ok(done) => {
      let Ok(()) = say(name, &done);

      Ok(None)
    }
    Err(fault) => Ok(Some(format!("  {name}: {fault}"))),
  }
}

fn press_one(source: &Path, grade: &Grade, into: &Path) -> Result<(), Unrendered> {
  let stir = Stir::default();
  let asked = screen()?;
  let Ok(size) = asked.pixels();
  let rendered = write_one(source, grade, &stir, size, into)?;

  let Ok(()) = say(&into.display().to_string(), &rendered);

  Ok(())
}
