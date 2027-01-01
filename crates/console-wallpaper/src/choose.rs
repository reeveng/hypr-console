//! Which picture is up.
//!
//! Nothing that draws a picture is in this file and nothing in this file draws
//! one. What is here is the table: a set of pictures, each saying what outside
//! it answers, and the rule for picking one when the outside has been read.
//!
//! A picture may name four things, and any of them it does not name it answers
//! all of. The part of the day, from the sun. The weather, from a service. The
//! season, from where the sun is on the ecliptic, which gets the southern
//! hemisphere right without being told about it. And the moon, which needs
//! nothing but a clock.
//!
//! The rule is that the most particular picture wins: the one naming the most
//! things that are true. A picture for a full-moon winter night beats one for
//! any winter night, which beats one for any night, which beats one that names
//! nothing at all. That makes a set easy to grow, because a picture for a case
//! no one has covered yet can be added without a line of any other picture
//! changing.
//!
//! Pictures that are equally particular take turns. The turn is the clock cut
//! into two hour lengths, so one of them holds for a couple of hours and the
//! next of the same standing takes it from there, and the set of them comes
//! round again by the end of the day. That is what makes a set worth growing
//! sideways as well as downwards: a second picture for a clear summer day is
//! half of the clear summer days rather than a picture no one ever sees.
//!
//! Which of them goes first is the order they are written down in. It is
//! arbitrary, and it is arbitrary in a way someone can see and reorder, which
//! is more than picking at random would give them.

use console_core_arithmetic::WithinLimitsAdd;
use std::io;
use std::path::PathBuf;

use crate::moon::Moon;
use crate::place::{self, FileStatus, WallpaperFiles};
use crate::render::Stir;
use crate::sun::{Season, Sky};
use crate::units::UnixSeconds;
use console_operating_system_atomic_writes::{Effect, Reader, Stored, Unwritten, filesystem};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_u64};
use console_device_geolocation::Coordinates;
use console_repository::WorkingDirectory;
use console_weather_client::conditions::Weather;

pub const HOLD_SECONDS: f64 = 2.0 * 60.0 * 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Turn(pub u64);

impl Turn {
  pub fn at(seconds: impl Into<UnixSeconds>) -> Result<Turn, Never> {
    let Ok(turn) = toward_zero_u64(
      <_ as ::core::convert::Into<crate::units::UnixSeconds>>::into(seconds)
        .0
        .max(0.0)
        / HOLD_SECONDS,
    );

    Ok(Turn(turn))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outside {
  pub sky: Sky,
  pub season: Season,
  pub moon: Moon,
  pub weather: Option<Weather>,
}

impl Outside {
  pub fn at(
    here: &Coordinates,
    seconds: impl Into<UnixSeconds>,
    weather: Option<Weather>,
  ) -> Result<Outside, Never> {
    let when = <_ as ::core::convert::Into<crate::units::UnixSeconds>>::into(seconds);
    let Ok(moon) = crate::moon::moon(when);
    let Ok(season) = crate::sun::season(here, when);
    let Ok(sky) = crate::sun::sky(here, when);

    Ok(Outside {
      sky,
      season,
      moon,
      weather,
    })
  }
}

#[derive(Debug, Clone)]

pub struct Picture {
  pub name: String,

  pub says: String,

  pub by: String,

  pub from: String,

  pub sha256: String,

  pub grade: Option<crate::grade::Grade>,

  pub sky: Vec<String>,

  pub weather: Vec<String>,

  pub season: Vec<String>,

  pub moon: Vec<String>,
}

pub(super) fn specificity(tags: [&[String]; 4], outside: &Outside) -> Result<Option<u32>, Never> {
  let Ok(sky) = outside.sky.word();
  let Ok(weather) = outside.weather.map(Weather::word).transpose();
  let Ok(season) = outside.season.word();
  let Ok(moon) = outside.moon.word();
  let mut score: u32 = 0;

  for (list, word) in tags
    .into_iter()
    .zip([Some(sky), weather, Some(season), Some(moon)])
  {
    match list {
      [] => {
        continue;
      }
      [_, ..] => {}
    }

    let matches = TagMatch::from(word.is_some_and(|tag| {
      list
        .iter()
        .any(|candidate| candidate.trim().eq_ignore_ascii_case(tag))
    }));

    match matches {
      TagMatch::Excluded => return Ok(None),
      TagMatch::Included => {}
    }

    score = score.within_limits_add(1);
  }

  Ok(Some(score))
}

enum TagMatch {
  Included,
  Excluded,
}

impl From<bool> for TagMatch {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}

#[derive(Debug, Clone)]

pub struct Set {
  pub stir: Stir,

  pub pictures: Vec<Picture>,
}

fn keep_best<T>(
  standing: &mut Vec<T>,
  best: &mut u32,
  picture: T,
  score: u32,
) -> Result<(), Never> {
  match score.cmp(best) {
    std::cmp::Ordering::Greater => {
      standing.clear();
      *best = score;
      standing.push(picture);
    }
    std::cmp::Ordering::Equal => standing.push(picture),
    std::cmp::Ordering::Less => {}
  }

  Ok(())
}

fn standing_at<T: Copy>(standing: &[T], turn: Turn) -> Result<Option<T>, Never> {
  let Ok(count) = fitted::<_, u64>(standing.len());
  let round = match turn.0.checked_rem(count) {
    Some(round) => round,
    None => return Ok(None),
  };
  let Ok(at) = index(round);

  Ok(standing.get(at).copied())
}

pub(super) fn rotate<T: Copy>(
  matches: impl Iterator<Item = (T, u32)>,
  turn: Turn,
) -> Result<Option<T>, Never> {
  let mut standing = Vec::new();
  let mut best = 0;

  for (picture, score) in matches {
    let Ok(()) = keep_best(&mut standing, &mut best, picture, score);
  }

  standing_at(&standing, turn)
}

pub fn choose<'a>(
  pictures: &'a [Picture],
  outside: &Outside,
  turn: Turn,
) -> Result<Option<&'a Picture>, Never> {
  choose_from(pictures.iter(), outside, turn)
}

pub(super) fn choose_from<'a>(
  pictures: impl Iterator<Item = &'a Picture>,
  outside: &Outside,
  turn: Turn,
) -> Result<Option<&'a Picture>, Never> {
  rotate(
    pictures.flat_map(|picture| {
      let tags = [
        ::core::convert::AsRef::<[_]>::as_ref(&picture.sky),
        &picture.weather,
        &picture.season,
        &picture.moon,
      ];
      let Ok(matched) = specificity(tags, outside);
      matched.map(|score| (picture, score))
    }),
    turn,
  )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
  pub selection: Selection,
  pub picture: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
  Following,
  Still,
  Live(String),
}

impl Default for Wanted {
  fn default() -> Self {
    Wanted {
      selection: Selection::Following,
      picture: String::new(),
    }
  }
}

impl Set {
  #[must_use = "this effect does nothing until it is run"]
  pub fn load<Files: WorkingDirectory + Reader>() -> impl Effect<Option<Self>, Never, Files> {
    |files: &mut Files| {
      let Ok(at) = place::table().run(files);
      let Ok(stored) = console_operating_system_atomic_writes::read(&at).run(files);

      match stored {
        Stored::Text(held) => Self::read(&held),
        Stored::Absent => Ok(None),
        Stored::Failed(fault) => {
          console_core_logging::warn!("{}: {fault}", at.display());

          Ok(None)
        }
      }
    }
  }

  pub fn read(held: &str) -> Result<Option<Set>, Never> {
    Ok(match toml::from_str(held) {
      Ok(set) => Some(set),
      Err(fault) => {
        console_core_logging::warn!("the picture table will not parse: {fault}");

        None
      }
    })
  }
}

#[derive(Debug)]
pub enum Unchosen {
  NoConfigurationFolder,
  CreateFolder(PathBuf, io::Error),
  Write(Unwritten),
}

impl std::fmt::Display for Unchosen {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unchosen::NoConfigurationFolder => {
        write!(to, "This machine will not say whose home to write it in.")
      }
      Unchosen::CreateFolder(at, fault) => {
        write!(to, "{} could not be made: {fault}", at.display())
      }
      Unchosen::Write(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for Unchosen {}

impl Wanted {
  pub fn scene(&self) -> Result<Option<&str>, Never> {
    Ok(match &self.selection {
      Selection::Following | Selection::Still => None,
      Selection::Live(name) => Some(name.as_str()),
    })
  }

  pub fn read(held: &str) -> Result<Self, Never> {
    Ok(match toml::from_str(held) {
      Ok(wanted) => wanted,
      Err(fault) => {
        console_core_logging::warn!("what was asked of the wallpaper will not parse: {fault}");

        Wanted::default()
      }
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn load<Dependency: WallpaperFiles>() -> impl Effect<Self, Never, Dependency> {
    |wallpapers: &mut Dependency| {
      let Ok(at) = place::config_path().run(wallpapers.places());

      let path = match at {
        Some(path) => path,
        None => return Ok(Wanted::default()),
      };

      let Ok(said) = console_operating_system_atomic_writes::read(&path).run(wallpapers.files());

      match said {
        Stored::Text(held) => Wanted::read(&held),
        Stored::Absent => Ok(Wanted::default()),
        Stored::Failed(fault) => {
          console_core_logging::warn!("{}: {fault}", path.display());

          Ok(Wanted::default())
        }
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn save<Dependency: WallpaperFiles>(&self) -> impl Effect<(), Unchosen, Dependency> {
    move |wallpapers: &mut Dependency| {
      let Ok(configured) = place::config_path().run(wallpapers.places());
      let path = configured.ok_or(Unchosen::NoConfigurationFolder)?;
      let files = wallpapers.files();

      match path.parent() {
        Some(folder) => {
          filesystem::create_folders(folder)
            .run(files)
            .map_err(|fault| Unchosen::CreateFolder(folder.to_path_buf(), fault))?;
        }
        None => {}
      }

      let Ok(written) = self.serialize();

      console_operating_system_atomic_writes::whole(&path, written.as_bytes())
        .run(files)
        .map_err(Unchosen::Write)
    }
  }

  pub fn serialize(&self) -> Result<String, Never> {
    Ok(match toml::to_string(self) {
      Ok(written) => written,
      Err(fault) => {
        console_core_logging::warn!("writing down what was asked: {fault}");

        String::new()
      }
    })
  }
}

pub fn pinned<'a>(pictures: &'a [Picture], asked: &Wanted) -> Result<Option<&'a Picture>, Never> {
  Ok(match asked.selection {
    Selection::Following => None,
    Selection::Still | Selection::Live(_) => pictures
      .iter()
      .find(|picture| picture.name == asked.picture),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn still<Dependency: WallpaperFiles>(
  outside: &Outside,
  turn: Turn,
) -> impl Effect<Option<PathBuf>, Never, Dependency>
where
  Dependency::Files: WorkingDirectory,
{
  move |wallpapers: &mut Dependency| still_picture(outside, turn, wallpapers)
}

fn loaded_pictures(set: &Option<Set>) -> Result<&[Picture], Never> {
  Ok(match set {
    Some(table) => &table.pictures,
    None => &[],
  })
}

fn placed<Dependency: WallpaperFiles>(
  name: &str,
  wallpapers: &mut Dependency,
) -> Result<Option<PathBuf>, Never>
where
  Dependency::Files: WorkingDirectory,
{
  let Ok(found) = place::picture(name).run(wallpapers);
  let (moving, still) = match found {
    Some(picture) => picture,
    None => return Ok(None),
  };
  let Ok(status) = place::file_status(&still).run(wallpapers.files());

  Ok(Some(match status {
    FileStatus::File => still,
    FileStatus::Other => moving,
  }))
}

fn still_picture<Dependency: WallpaperFiles>(
  outside: &Outside,
  turn: Turn,
  wallpapers: &mut Dependency,
) -> Result<Option<PathBuf>, Never>
where
  Dependency::Files: WorkingDirectory,
{
  let Ok(set) = Set::load().run(wallpapers.files());
  let Ok(pictures) = loaded_pictures(&set);
  let Ok(rules) = crate::rules::installed().run(wallpapers);
  let Ok(picked) = crate::rules::pick(&rules, pictures, outside, turn);
  let name = match picked {
    Some(name) => name,
    None => return Ok(None),
  };

  placed(name, wallpapers)
}

pub fn pick<'a>(
  pictures: &'a [Picture],
  asked: &Wanted,
  outside: &Outside,
  turn: Turn,
) -> Result<Option<&'a Picture>, Never> {
  let pinned = pinned(pictures, asked)?;

  match pinned {
    Some(pinned_2) => return Ok(Some(pinned_2)),
    None => {}
  }

  let chosen = choose(pictures, outside, turn)?;

  Ok(chosen.or_else(|| pictures.first()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;
  use std::ffi::OsString;
  use std::fs::Permissions;
  use std::os::unix::fs::PermissionsExt;
  use std::path::Path;

  use console_device_locations::{Base, Locations};

  struct Entry {
    name: &'static str,
    sky: &'static [&'static str],
    weather: &'static [&'static str],
    season: &'static [&'static str],
    moon: &'static [&'static str],
  }

  const ANYTHING: Entry = Entry {
    name: "",
    sky: &[],
    weather: &[],
    season: &[],
    moon: &[],
  };

  const TERRARIUM: Entry = Entry {
    name: "terrarium",
    ..ANYTHING
  };
  const STAR_RIDE: Entry = Entry {
    name: "star-ride",
    sky: &["night"],
    ..ANYTHING
  };
  const DANCING_FROGS: Entry = Entry {
    name: "dancing-frogs",
    sky: &["night"],
    ..ANYTHING
  };
  const COZY_WINTER: Entry = Entry {
    name: "cozy-winter",
    sky: &["night"],
    weather: &["snow"],
    ..ANYTHING
  };
  const LAZY_RIVER: Entry = Entry {
    name: "lazy-river",
    sky: &["day"],
    weather: &["clear"],
    ..ANYTHING
  };

  const SET: [Entry; 4] = [TERRARIUM, STAR_RIDE, COZY_WINTER, LAZY_RIVER];

  const WINTER: Outside = Outside {
    sky: Sky::Day,
    weather: None,
    season: Season::Winter,
    moon: Moon::New,
  };

  const FIRST: Turn = Turn(0);

  fn pictures(entries: &[Entry]) -> Result<Vec<Picture>, Never> {
    let words = |list: &[&str]| list.iter().map(|word| (*word).to_string()).collect();

    Ok(
      entries
        .iter()
        .map(|entry| Picture {
          name: entry.name.to_string(),
          says: entry.name.to_string(),
          by: String::new(),
          from: String::new(),
          sha256: String::new(),
          grade: None,
          sky: words(entry.sky),
          weather: words(entry.weather),
          season: words(entry.season),
          moon: words(entry.moon),
        })
        .collect(),
    )
  }

  fn chosen<'a>(
    pictures: &'a [Picture],
    outside: &Outside,
    turn: Turn,
  ) -> Result<Option<&'a str>, Never> {
    let Ok(chosen) = choose(pictures, outside, turn);

    Ok(chosen.map(|picture| picture.name.as_str()))
  }

  fn asked_for<'a>(
    pictures: &'a [Picture],
    asked: &Wanted,
    outside: &Outside,
    turn: Turn,
  ) -> Result<Option<&'a str>, Never> {
    let Ok(wanted) = pick(pictures, asked, outside, turn);

    Ok(wanted.map(|picture| picture.name.as_str()))
  }

  fn pin<'a>(pictures: &'a [Picture], asked: &Wanted) -> Result<Option<&'a str>, Never> {
    let Ok(pinned) = pinned(pictures, asked);

    Ok(pinned.map(|picture| picture.name.as_str()))
  }

  #[test]
  fn the_most_particular_picture_wins() {
    let Ok(set) = pictures(&SET);
    let snowing = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Snow),
      ..WINTER
    };

    assert_eq!(chosen(&set, &snowing, FIRST), Ok(Some("cozy-winter")));
  }

  #[test]
  fn a_picture_for_a_part_of_the_day_beats_one_for_anything() {
    let Ok(set) = pictures(&SET);
    let raining = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Rain),
      ..WINTER
    };

    assert_eq!(chosen(&set, &raining, FIRST), Ok(Some("star-ride")));
  }

  #[test]
  fn an_outside_nothing_answers_falls_to_the_picture_that_names_nothing() {
    let Ok(set) = pictures(&SET);
    let foggy = Outside {
      sky: Sky::Dusk,
      weather: Some(Weather::Fog),
      ..WINTER
    };

    assert_eq!(chosen(&set, &foggy, FIRST), Ok(Some("terrarium")));
  }

  #[test]
  fn a_picture_naming_a_weather_is_not_chosen_when_there_is_none_to_read() {
    let Ok(set) = pictures(&SET);
    let night = Outside {
      sky: Sky::Night,
      ..WINTER
    };

    assert_eq!(chosen(&set, &night, FIRST), Ok(Some("star-ride")));
  }

  #[test]
  fn a_picture_may_be_chosen_by_the_season_and_by_the_moon() {
    let Ok(set) = pictures(&[
      TERRARIUM,
      Entry {
        name: "first-snow",
        season: &["winter"],
        ..ANYTHING
      },
      Entry {
        name: "moonlit",
        moon: &["full"],
        ..ANYTHING
      },
    ]);
    let snowy = Outside {
      moon: Moon::Waning,
      ..WINTER
    };
    let moonlit = Outside {
      moon: Moon::Full,
      season: Season::Summer,
      ..snowy
    };

    assert_eq!(chosen(&set, &snowy, FIRST), Ok(Some("first-snow")));
    assert_eq!(chosen(&set, &moonlit, FIRST), Ok(Some("moonlit")));
  }

  #[test]
  fn a_sunset_and_the_dusk_after_it_are_different_outsides() {
    let Ok(set) = pictures(&[
      TERRARIUM,
      Entry {
        name: "golden",
        sky: &["sunrise", "sunset"],
        ..ANYTHING
      },
    ]);
    let sunset = Outside {
      sky: Sky::Sunset,
      ..WINTER
    };
    let dusk = Outside {
      sky: Sky::Dusk,
      ..WINTER
    };

    assert_eq!(chosen(&set, &sunset, FIRST), Ok(Some("golden")));
    assert_eq!(chosen(&set, &dusk, FIRST), Ok(Some("terrarium")));
  }

  #[test]
  fn a_set_holding_nothing_chooses_nothing() {
    let clear = Outside {
      weather: Some(Weather::Clear),
      ..WINTER
    };

    assert_eq!(chosen(&[], &clear, FIRST), Ok(None));
  }

  #[test]
  fn pictures_of_the_same_standing_take_turns() {
    let Ok(set) = pictures(&[TERRARIUM, STAR_RIDE, DANCING_FROGS]);
    let night = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Rain),
      ..WINTER
    };
    let name = |turn: u64| chosen(&set, &night, Turn(turn));

    assert_eq!(name(0), Ok(Some("star-ride")));
    assert_eq!(name(1), Ok(Some("dancing-frogs")));
    assert_eq!(name(2), Ok(Some("star-ride")));
    assert_eq!(name(3), Ok(Some("dancing-frogs")));
  }

  #[test]
  fn a_more_particular_picture_does_not_take_turns_with_a_less_particular_one() {
    let Ok(set) = pictures(&[STAR_RIDE, DANCING_FROGS, COZY_WINTER]);
    let snowing = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Snow),
      ..WINTER
    };

    for turn in 0..6 {
      assert_eq!(
        chosen(&set, &snowing, Turn(turn)),
        Ok(Some("cozy-winter")),
        "turn {turn}"
      );
    }
  }

  #[test]
  fn a_set_where_nothing_ties_says_the_same_thing_all_day() {
    let Ok(set) = pictures(&SET);
    let night = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Snow),
      ..WINTER
    };

    for turn in 0..12 {
      assert_eq!(chosen(&set, &night, Turn(turn)), Ok(Some("cozy-winter")));
    }
  }

  #[test]
  fn a_turn_is_two_hours_of_the_clock() {
    let hour = 60.0 * 60.0;

    assert_eq!(Turn::at(0.0), Ok(Turn(0)));
    assert_eq!(Turn::at(hour), Ok(Turn(0)));
    assert_eq!(Turn::at(2.0 * hour), Ok(Turn(1)));
    assert_eq!(Turn::at(2.0 * hour - 1.0), Ok(Turn(0)));
    assert_eq!(Turn::at(24.0 * hour), Ok(Turn(12)));
  }

  #[test]
  fn a_pinned_picture_is_the_one_that_is_up() {
    let Ok(set) = pictures(&SET);
    let asked = Wanted {
      selection: Selection::Still,
      picture: "lazy-river".to_string(),
    };
    let snowing = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Snow),
      ..WINTER
    };

    assert_eq!(
      asked_for(&set, &asked, &snowing, FIRST),
      Ok(Some("lazy-river"))
    );
  }

  #[test]
  fn a_pinned_picture_that_is_gone_goes_back_to_following_the_weather() {
    let Ok(set) = pictures(&SET);
    let asked = Wanted {
      selection: Selection::Still,
      picture: "sledding".to_string(),
    };
    let snowing = Outside {
      sky: Sky::Night,
      weather: Some(Weather::Snow),
      ..WINTER
    };

    assert_eq!(
      asked_for(&set, &asked, &snowing, FIRST),
      Ok(Some("cozy-winter"))
    );
  }

  #[test]
  fn a_pinned_picture_is_known_without_anything_being_asked_of_the_weather() {
    let Ok(set) = pictures(&SET);
    let pinned_on = Wanted {
      selection: Selection::Still,
      picture: "lazy-river".to_string(),
    };
    let following = Wanted {
      selection: Selection::Following,
      picture: "lazy-river".to_string(),
    };
    let gone = Wanted {
      selection: Selection::Still,
      picture: "sledding".to_string(),
    };

    assert_eq!(pin(&set, &pinned_on), Ok(Some("lazy-river")));
    assert_eq!(pin(&set, &following), Ok(None));
    assert_eq!(pin(&set, &gone), Ok(None));
  }

  #[test]
  fn a_pinned_picture_does_not_take_turns_with_anything() {
    let Ok(set) = pictures(&[STAR_RIDE, DANCING_FROGS]);
    let asked = Wanted {
      selection: Selection::Still,
      picture: "star-ride".to_string(),
    };
    let night = Outside {
      sky: Sky::Night,
      ..WINTER
    };

    for turn in 0..6 {
      assert_eq!(
        asked_for(&set, &asked, &night, Turn(turn)),
        Ok(Some("star-ride")),
        "turn {turn}"
      );
    }
  }

  struct HomeDirectory {
    path: PathBuf,
    files: place::LocalFiles,
  }

  impl Locations for HomeDirectory {
    fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
      Ok(match name {
        console_device_locations::HOME => Some(self.path.as_os_str().to_os_string()),
        _ => None,
      })
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      Ok(match name {
        "XDG_RUNTIME_DIR" => self.path.to_str().map(str::to_owned),
        _ => None,
      })
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _at: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  impl WallpaperFiles for HomeDirectory {
    type Places = Self;
    type Files = place::LocalFiles;

    fn places(&mut self) -> &mut Self {
      self
    }

    fn files(&mut self) -> &mut Self::Files {
      &mut self.files
    }
  }

  #[test]
  fn wallpaper_selection_and_scenes_use_the_supplied_home() -> Result<(), Box<dyn Error>> {
    let mut home = prepared_home()?;
    let asked = Wanted {
      selection: Selection::Live("snow".to_string()),
      picture: "star-ride".to_string(),
    };
    assert_eq!(Wanted::load().run(&mut home), Ok(Wanted::default()));

    asked.save().run(&mut home)?;

    let Ok(saved) = Wanted::load().run(&mut home);
    assert_eq!(saved, asked);
    assert_eq!(crate::scene::selected(&saved).run(&mut home), Ok(None));

    check_scenes(&saved, &mut home)?;
    publish_both(&mut home)?;
    let light = crate::scene::Light {
      sky: Sky::Dusk,
      season: Season::Winter,
      moon: Moon::New,
    };
    light.publish().run(&mut home)?;
    for (name, expected) in [
      ("wallpaper-weather", "clear"),
      ("wallpaper-sky", "dusk"),
      ("wallpaper-season", "winter"),
      ("wallpaper-moon", "new"),
    ] {
      let path = home.path.join("console").join(name);
      let Ok(stored) = console_operating_system_atomic_writes::read(&path).run(home.files());
      assert_eq!(stored, Stored::Text(expected.to_string()));
    }

    place::LocalFiles::run(filesystem::remove_folder_tree(&home.path))?;

    Ok(())
  }

  fn prepared_home() -> Result<HomeDirectory, Box<dyn Error>> {
    let path = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("wallpaper-selection"),
    )?;

    Ok(HomeDirectory {
      path,
      files: place::LocalFiles,
    })
  }

  fn publish_both(home: &mut HomeDirectory) -> Result<(), Box<dyn Error>> {
    let weather = home.path.join("console/wallpaper-weather");

    for (observed, expected) in [(Weather::Rain, "rain"), (Weather::Clear, "clear")] {
      crate::scene::publish_weather(observed).run(home)?;
      let Ok(stored) = console_operating_system_atomic_writes::read(&weather).run(home.files());
      assert_eq!(stored, Stored::Text(expected.to_string()));
    }

    Ok(())
  }

  fn check_scenes(saved: &Wanted, home: &mut impl WallpaperFiles) -> Result<(), Box<dyn Error>> {
    let Ok(config) = Base::Configuration.ours().run(home.places());
    let directory = config.ok_or("missing fixture configuration directory")?;
    let folder = directory.join(crate::scene::DIRECTORY);
    let snow = folder.join("snow");
    let notes = folder.join("notes");
    let files = home.files();
    filesystem::create_folders(&folder).run(files)?;
    console_operating_system_atomic_writes::whole_with_permissions(&snow, b"", Permissions::from_mode(0o700))
      .run(files)?;
    console_operating_system_atomic_writes::whole(&notes, b"").run(files)?;

    assert_eq!(
      crate::scene::every().run(home),
      Ok(vec!["snow".to_string()])
    );
    assert_eq!(crate::scene::selected(saved).run(home), Ok(Some(snow)));

    Ok(())
  }

  fn shipped() -> Result<Set, Box<dyn Error>> {
    let Ok(set) = place::LocalFiles::run(Set::load());

    set.ok_or_else(|| Box::from("could not load the shipped wallpaper table"))
  }

  #[test]
  fn no_two_pictures_in_the_shipped_table_are_called_the_same_thing() -> Result<(), Box<dyn Error>>
  {
    let set = shipped()?;
    let mut seen = std::collections::BTreeSet::new();

    for picture in &set.pictures {
      assert!(
        seen.insert(picture.name.clone()),
        "two pictures called {}",
        picture.name
      );
    }

    Ok(())
  }

  #[test]
  fn the_shipped_table_shows_more_than_one_picture_over_a_clear_day() -> Result<(), Box<dyn Error>>
  {
    let set = shipped()?;
    let clear = Outside {
      sky: Sky::Day,
      weather: Some(Weather::Clear),
      season: Season::Summer,
      moon: Moon::New,
    };
    let over_a_day: Vec<Option<&str>> = (0..12)
      .map(|turn| {
        let Ok(chosen) = chosen(&set.pictures, &clear, Turn(turn));

        chosen
      })
      .collect();
    let how_many: std::collections::BTreeSet<Option<&str>> = over_a_day.iter().copied().collect();

    assert!(
      how_many.len() > 1,
      "a whole clear day showed only {over_a_day:?}"
    );

    Ok(())
  }

  #[test]
  fn a_file_that_is_not_one_reads_as_following_the_weather() {
    assert_eq!(Wanted::read("follow = maybe"), Ok(Wanted::default()));
    assert!(matches!(
      Wanted::read(""),
      Ok(Wanted {
        selection: Selection::Following,
        ..
      })
    ));
  }
}
