//! Write the wallpapers.
//!
//!     wallpaper-render                    render what the table names and this has not
//!     wallpaper-render --configured       render the saved selection during an update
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
//!
//! Updates require an explicit selection. Each complete pair records its own
//! theme so a failed download only retries that picture. Older versions left
//! a single theme for the whole set or no theme at all.

use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Reason, Takes, ValidationError,
};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_geometry::Size;
use console_device_internal_programs::{WALLPAPER_CONFIGURED, WALLPAPER_DROPPED, WALLPAPER_TAKE};
use console_core_never::Never;
use console_core_number_conversion::Float;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_device_screen::{CONFIGURATION, Screen};
use console_wallpaper::choose::{Picture, Selection, Set, Wanted};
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

enum Batch {
  Configured,
  All(Again),
}

enum Action {
  Set(Batch),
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

console_core_failures::failure! {
  #[derive(Debug)]
  enum Unrendered {
    NoOnes => "this machine will not say whose it is",
    Read(at: PathBuf, fault: std::io::Error) =>
      ("{} could not be read: {fault}", at.display()),
    Painting(fault: Unpainted) => "{fault}",
    Theme(fault: console_core_color::palette::WearingError) => "{fault}",
    Undeclared(reason: console_device_screen::Undeclared) => "{reason}",
    Grade(fault: InvalidGrade) => "{fault}",
    Holding(at: PathBuf, reason: std::io::Error) =>
      ("{} could not be made: {reason}", at.display()),
    Unwritten(reason: console_operating_system_atomic_writes::Unwritten) => "{reason}",
    Untabled(reason: toml::de::Error) => "the table does not parse: {reason}",
    NoCache => "nothing says where a cache is, so there is nowhere to keep what is fetched",
    BadName(named: String) => "{named:?} is not a single wallpaper file name",
    NotTheOne(wanted: String, found: String) =>
      "the source is not the one written down.\n    wanted {wanted}\n    found  {found}\n\
               Look at it, and if it is right put the new sum in theme/sky.toml.",
    SomeLeft(left: Vec<String>) => ("what could not be rendered:\n{}", left.join("\n")),
  }
}

impl std::error::Error for Unrendered {}

impl From<Unpainted> for Unrendered {
  fn from(fault: Unpainted) -> Self {
    Unrendered::Painting(fault)
  }
}

impl From<console_device_screen::Undeclared> for Unrendered {
  fn from(fault: console_device_screen::Undeclared) -> Self {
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
  flags: &[
    AGAIN,
    WALLPAPER_CONFIGURED,
    WALLPAPER_DROPPED,
    WALLPAPER_TAKE,
    INTO,
    CUBE,
    TRY,
  ],
  operands: Operands::Any("PATH"),
};

fn asked(words: &[String]) -> Result<(Action, Option<PathBuf>), ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(into) = line.value(INTO);
  let action = requested(&line)?;

  Ok((action, into.map(PathBuf::from)))
}

fn requested(line: &CommandLine<NoSubcommand>) -> Result<Action, ValidationError> {
  let flag = chosen(line)?;

  match flag {
    None => bare(line, Action::Set(Batch::All(Again::No))),
    Some(WALLPAPER_CONFIGURED) => bare(line, Action::Set(Batch::Configured)),
    Some(option) => action_for(line, option),
  }
}

fn action_for(line: &CommandLine<NoSubcommand>, chosen: Flag) -> Result<Action, ValidationError> {
  match chosen {
    AGAIN => bare(line, Action::Set(Batch::All(Again::Yes))),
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
  match line.one_of(&[
    AGAIN,
    WALLPAPER_CONFIGURED,
    WALLPAPER_DROPPED,
    WALLPAPER_TAKE,
    CUBE,
    TRY,
  ]) {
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
    Action::Set(batch) => press_batch(batch, into),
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
  let reading = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(at),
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
  found: std::io::Result<console_operating_system_atomic_writes::filesystem::DirectoryEntry>,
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

  LocalFiles::run(console_operating_system_atomic_writes::read_text(&at))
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
    console_operating_system_palette::LocalPalette::run(console_device_palette::current_settings());
  let worn = match console_core_color::palette::with_theme(&base, &settings) {
    Ok(worn) => worn,
    Err(fault) => return Err(Unrendered::Theme(fault)),
  };

  Ramp::read(&|name| worn.get(name).cloned()).map_err(Unrendered::Painting)
}

fn theme_said() -> Result<String, Unrendered> {
  let Ok(settings) =
    console_operating_system_palette::LocalPalette::run(console_device_palette::current_settings());
  let Ok(written) = settings.serialize();

  Ok(written)
}

struct RenderCache {
  again: Again,
  theme: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Cached {
  Current,
  Adopt,
  Render,
}

impl RenderCache {
  fn check(&self, at: &Path) -> Result<Cached, Unrendered> {
    match self.again {
      Again::Yes => return Ok(Cached::Render),
      Again::No => self.check_pair(at),
    }
  }

  fn check_pair(&self, at: &Path) -> Result<Cached, Unrendered> {
    let Ok(animation) = LocalFiles::run(place::file_status(&at.with_extension("webp")));
    let Ok(still) = LocalFiles::run(place::file_status(&at.with_extension("still.webp")));

    match (animation, still) {
      (place::FileStatus::File, place::FileStatus::File) => self.check_theme(at),
      (place::FileStatus::Other, _) | (_, place::FileStatus::Other) => Ok(Cached::Render),
    }
  }

  fn check_theme(&self, at: &Path) -> Result<Cached, Unrendered> {
    let stamp = read_stamp(&at.with_extension("theme"))?;

    match stamp {
      Some(theme) => self.compare(&theme, Cached::Current),
      None => self.legacy_theme(at),
    }
  }

  fn legacy_theme(&self, at: &Path) -> Result<Cached, Unrendered> {
    let previous = read_stamp(&at.with_file_name(".theme"))?;

    match previous {
      Some(theme) => self.compare(&theme, Cached::Adopt),
      None => Ok(Cached::Adopt),
    }
  }

  fn compare(&self, theme: &str, matching: Cached) -> Result<Cached, Unrendered> {
    Ok(match self.theme.as_str().cmp(theme) {
      std::cmp::Ordering::Equal => matching,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Cached::Render,
    })
  }

  fn stamp(&self, at: &Path) -> Result<(), Unrendered> {
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at.with_extension("theme"),
      self.theme.as_bytes(),
    ))
    .map_err(Unrendered::Unwritten)
  }
}

fn read_stamp(at: &Path) -> Result<Option<String>, Unrendered> {
  match LocalFiles::run(console_operating_system_atomic_writes::read_text(at)) {
    Ok(theme) => Ok(Some(theme)),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(None),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        Err(Unrendered::Read(at.to_path_buf(), fault))
      }
    },
  }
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
      LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
        holding,
      ))
      .map_err(|fault| Unrendered::Holding(holding.to_path_buf(), fault))?;
    }
    None => {}
  }

  let Ok(written) = cube(ramp, how, SIDE);

  LocalFiles::run(console_operating_system_atomic_writes::whole(into, written.as_bytes()))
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
      LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
        holding,
      ))
      .map_err(|fault| Unrendered::Holding(holding.to_path_buf(), fault))?;

      Ok(())
    }
    None => Ok(()),
  }
}

fn cube_beside(into: &Path) -> Result<PathBuf, Unrendered> {
  let Ok(spare) = LocalFiles::run(console_operating_system_atomic_writes::beside(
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
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(cube),
  ) {
    Ok(()) => Ok(()),
    Err(fault) => {
      eprintln!("wallpaper-render: cleaning up {}: {fault}", cube.display());

      Ok(())
    }
  }
}

fn store_pictures(into: &Path, rendered: &render::Rendered) -> Result<(), Unrendered> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &into.with_extension("webp"),
    &rendered.animation,
  ))
  .map_err(Unrendered::Unwritten)?;
  LocalFiles::run(console_operating_system_atomic_writes::whole(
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

fn press_batch(batch: Batch, into: Option<PathBuf>) -> Result<(), Unrendered> {
  let (loaded, again) = match batch {
    Batch::Configured => (saved_table(), Again::No),
    Batch::All(again) => (sky_table().map(Some), again),
  };
  let selected = loaded?;

  match selected {
    Some(table) => press_set(&table, again, into),
    None => Ok(()),
  }
}

fn saved_table() -> Result<Option<Set>, Unrendered> {
  let Ok(path) = place::LocalPlaces::run(place::config_path());
  let at = match path {
    Some(at) => at,
    None => return Ok(None),
  };

  let Ok(status) = LocalFiles::run(place::file_status(&at));

  match status {
    place::FileStatus::Other => Ok(None),
    place::FileStatus::File => selection_at(&at),
  }
}

fn selection_at(at: &Path) -> Result<Option<Set>, Unrendered> {
  let saved = LocalFiles::run(console_operating_system_atomic_writes::read_text(at))
    .map_err(|fault| Unrendered::Read(at.to_path_buf(), fault))?;
  let wanted = toml::from_str::<Wanted>(&saved).map_err(Unrendered::Untabled)?;
  configured_table(wanted, sky_table)
}

fn configured_table(
  wanted: Wanted,
  load: impl FnOnce() -> Result<Set, Unrendered>,
) -> Result<Option<Set>, Unrendered> {
  match wanted.selection {
    Selection::Live(_) => Ok(None),
    Selection::Following => load().map(Some),
    Selection::Still => {
      let mut table = load()?;
      table
        .pictures
        .retain(|picture| picture.name == wanted.picture);
      Ok((!table.pictures.is_empty()).then_some(table))
    }
  }
}

fn press_set(table: &Set, again: Again, into: Option<PathBuf>) -> Result<(), Unrendered> {
  let Ok(destination) = came_with(into);
  let theme = theme_said()?;
  let cache = RenderCache { again, theme };
  let size = screen_size()?;
  let Ok(()) = announce(table, size);
  let left = render_pictures(table, &cache, size, &destination)?;

  match left.len() {
    0 => Ok(()),
    1.. => Err(Unrendered::SomeLeft(left)),
  }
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

fn render_pictures(
  table: &Set,
  cache: &RenderCache,
  size: Size<u32>,
  into: &Path,
) -> Result<Vec<String>, Unrendered> {
  let mut left = Vec::new();

  for picture in &table.pictures {
    let fault = press_picture(picture, &table.stir, cache, size, into)?;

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
  cache: &RenderCache,
  size: Size<u32>,
  into: &Path,
) -> Result<Option<String>, Unrendered> {
  let name = place::Name::new(&picture.name)
    .map_err(|_bad_name| Unrendered::BadName(picture.name.clone()))?;
  let at = into.join(name);
  let cached = cache.check(&at)?;

  match cached {
    Cached::Current => Ok(None),
    Cached::Adopt => cache.stamp(&at).map(|()| None),
    Cached::Render => render_missing(picture, stir, cache, size, &at),
  }
}

fn render_missing(
  picture: &Picture,
  stir: &Stir,
  cache: &RenderCache,
  size: Size<u32>,
  at: &Path,
) -> Result<Option<String>, Unrendered> {
  match press_named(picture, stir, size, at) {
    Ok(done) => {
      cache.stamp(at)?;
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

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{filesystem, whole};
  use std::error::Error;

  fn pictures() -> Result<Set, Unrendered> {
    toml::from_str(
      "[[picture]]\nname='lake'\nsays='Lake'\n[[picture]]\nname='hill'\nsays='Hill'\n",
    )
    .map_err(Unrendered::Untabled)
  }

  #[test]
  fn a_live_scene_skips_even_its_fallback_picture() -> Result<(), Box<dyn Error>> {
    let wanted = toml::from_str("follow=false\npicture='lake'\nscene='seascape'")?;
    let table = configured_table(wanted, || Err(Unrendered::NoCache))?;
    assert!(table.is_none());
    Ok(())
  }

  #[test]
  fn only_rotation_uses_the_whole_set() -> Result<(), Box<dyn Error>> {
    for (saved, expected) in [
      ("follow=true\npicture=''", vec!["lake", "hill"]),
      ("follow=false\npicture='hill'", vec!["hill"]),
      ("follow=false\npicture='custom'", vec![]),
      ("follow=false\npicture=''", vec![]),
    ] {
      let wanted = toml::from_str(saved)?;
      let table = configured_table(wanted, pictures)?;
      let names: Vec<_> = table
        .iter()
        .flat_map(|set| &set.pictures)
        .map(|picture| picture.name.as_str())
        .collect();
      assert_eq!(names, expected);
    }

    Ok(())
  }

  #[test]
  fn a_complete_pair_survives_an_unfinished_batch() -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("wallpaper-cache"),
    )?;
    let cache = RenderCache {
      again: Again::No,
      theme: "forest".to_owned(),
    };
    let lake = folder.join("lake");
    check_legacy(&cache, &lake)?;
    check_batch(&cache, &lake)?;
    check_refresh(cache, &lake)?;
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }

  fn check_legacy(cache: &RenderCache, lake: &Path) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(whole(&lake.with_extension("webp"), b"animation"))?;
    let incomplete = cache.check(lake)?;
    assert_eq!(incomplete, Cached::Render);
    LocalFiles::run(whole(&lake.with_extension("still.webp"), b"still"))?;
    let legacy = cache.check(lake)?;
    assert_eq!(legacy, Cached::Adopt);
    Ok(())
  }

  fn check_batch(cache: &RenderCache, lake: &Path) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(whole(&lake.with_file_name(".theme"), b"old"))?;
    let old = cache.check(lake)?;
    assert_eq!(old, Cached::Render);
    cache.stamp(lake)?;
    let current = cache.check(lake)?;
    let missing = cache.check(&lake.with_file_name("hill"))?;
    assert_eq!(current, Cached::Current);
    assert_eq!(missing, Cached::Render);
    Ok(())
  }

  fn check_refresh(mut cache: RenderCache, lake: &Path) -> Result<(), Unrendered> {
    cache.again = Again::Yes;
    let forced = cache.check(lake)?;
    assert_eq!(forced, Cached::Render);
    cache.again = Again::No;
    cache.theme = "ocean".to_owned();
    let changed = cache.check(lake)?;
    assert_eq!(changed, Cached::Render);
    Ok(())
  }
}
