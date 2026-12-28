//! Per-picture overrides for the automatic wallpaper rotation.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{Effect, Reader, filesystem};
use console_core_never::Never;
use console_core_places::{Base, Locations};
use console_weather_client::conditions::Weather;

use crate::choose::{self, Outside, Picture, Turn};
use crate::moon::Moon;
use crate::place::{self, Name, WallpaperFiles};
use crate::sun::{Season, Sky};

#[derive(Debug, Clone, Copy)]
pub enum Category {
  Time,
  Weather,
  Season,
  Moon,
}

impl Category {
  pub const EVERY: [Self; 4] = [Self::Time, Self::Weather, Self::Season, Self::Moon];

  pub const fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Time => "Time of day",
      Self::Weather => "Weather",
      Self::Season => "Season",
      Self::Moon => "Moon phase",
    })
  }

  pub fn options(self) -> Result<Vec<&'static str>, Never> {
    match self {
      Self::Time => [
        Sky::Dawn,
        Sky::Sunrise,
        Sky::Day,
        Sky::Sunset,
        Sky::Dusk,
        Sky::Night,
      ]
      .into_iter()
      .map(Sky::word)
      .collect(),
      Self::Weather => Weather::EVERY.into_iter().map(Weather::word).collect(),
      Self::Season => Season::EVERY.into_iter().map(Season::word).collect(),
      Self::Moon => Moon::EVERY.into_iter().map(Moon::word).collect(),
    }
  }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
  pub automatic: bool,
  sky: Tags,
  weather: Tags,
  season: Tags,
  moon: Tags,
}

pub enum RuleMode {
  Automatic,
  Manual,
}

impl From<bool> for RuleMode {
  fn from(automatic: bool) -> Self {
    match automatic {
      true => Self::Automatic,
      false => Self::Manual,
    }
  }
}

enum ConditionsLimit {
  WithinLimit,
  Exceeded,
}

impl From<bool> for ConditionsLimit {
  fn from(exceeded: bool) -> Self {
    match exceeded {
      true => Self::Exceeded,
      false => Self::WithinLimit,
    }
  }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
struct Tags(Vec<String>);

impl<'de> serde::Deserialize<'de> for Tags {
  fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
    reader.deserialize_seq(ReadTags)
  }
}

enum Taken {
  Done(Vec<String>),
  Full(Vec<String>),
}

fn take_tags<'de, S: serde::de::SeqAccess<'de>>(reader: &mut S) -> Result<Taken, S::Error> {
  let mut tags = Vec::new();

  for _ in 0..64 {
    let next = reader.next_element::<String>()?;

    match next {
      Some(tag) => accept_tag(&mut tags, tag)?,
      None => return Ok(Taken::Done(tags)),
    }
  }

  Ok(Taken::Full(tags))
}

fn accept_tag<E: serde::de::Error>(tags: &mut Vec<String>, tag: String) -> Result<(), E> {
  match tag.len().cmp(&256) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      tags.push(tag);

      Ok(())
    }
    std::cmp::Ordering::Greater => Err(E::custom("wallpaper condition exceeds 256 bytes")),
  }
}

fn reject_extra_tag<'de, S: serde::de::SeqAccess<'de>>(
  reader: &mut S,
  tags: Vec<String>,
) -> Result<Tags, S::Error> {
  let excess = reader.next_element::<serde::de::IgnoredAny>()?;

  match ConditionsLimit::from(excess.is_some()) {
    ConditionsLimit::Exceeded => Err(serde::de::Error::custom(
      "wallpaper rule has more than 64 conditions in a category",
    )),
    ConditionsLimit::WithinLimit => Ok(Tags(tags)),
  }
}

struct ReadTags;

impl<'de> serde::de::Visitor<'de> for ReadTags {
  type Value = Tags;

  fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    to.write_str("at most 64 wallpaper conditions, each at most 256 bytes")
  }

  fn visit_seq<S: serde::de::SeqAccess<'de>>(self, mut reader: S) -> Result<Tags, S::Error> {
    let taken = take_tags(&mut reader)?;

    match taken {
      Taken::Done(tags) => Ok(Tags(tags)),
      Taken::Full(tags) => reject_extra_tag(&mut reader, tags),
    }
  }
}

impl Rule {
  pub fn bundled(picture: &Picture) -> Result<Self, Never> {
    Ok(Self {
      automatic: true,
      sky: Tags(picture.sky.clone()),
      weather: Tags(picture.weather.clone()),
      season: Tags(picture.season.clone()),
      moon: Tags(picture.moon.clone()),
    })
  }

  pub fn tags(&self, category: Category) -> Result<&[String], Never> {
    Ok(match category {
      Category::Time => &self.sky.0,
      Category::Weather => &self.weather.0,
      Category::Season => &self.season.0,
      Category::Moon => &self.moon.0,
    })
  }

  pub fn toggle(&mut self, category: Category, tag: &str) -> Result<(), Never> {
    let tags = tags_for(self, category)?;
    let ::core::result::Result::Ok(prior) =
      ::console_core_number_conversion::fixed_index(tags.len());
    tags.retain(|entry| !entry.trim().eq_ignore_ascii_case(tag));
    let Ok(()) = restore_if_same(tags, tag, prior);
    self.automatic = true;

    Ok(())
  }

  fn specificity(&self, outside: &Outside) -> Result<Option<u32>, Never> {
    let Ok(mode) = self.mode();

    match mode {
      RuleMode::Manual => Ok(None),
      RuleMode::Automatic => choose::specificity(
        [&self.sky.0, &self.weather.0, &self.season.0, &self.moon.0],
        outside,
      ),
    }
  }

  pub fn mode(&self) -> Result<RuleMode, Never> {
    Ok(RuleMode::from(self.automatic))
  }

  pub fn toggle_mode(&mut self) -> Result<(), Never> {
    let Ok(mode) = self.mode();
    self.automatic = match mode {
      RuleMode::Automatic => false,
      RuleMode::Manual => true,
    };

    Ok(())
  }
}

fn tags_for(rule: &mut Rule, category: Category) -> Result<&mut Vec<String>, Never> {
  Ok(match category {
    Category::Time => &mut rule.sky.0,
    Category::Weather => &mut rule.weather.0,
    Category::Season => &mut rule.season.0,
    Category::Moon => &mut rule.moon.0,
  })
}

fn restore_if_same(tags: &mut Vec<String>, tag: &str, prior: u64) -> Result<(), Never> {
  let Ok(remaining) = ::console_core_number_conversion::fixed_index(tags.len());

  match remaining.cmp(&prior) {
    std::cmp::Ordering::Equal => tags.push(tag.to_string()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  Ok(())
}

pub type Rules = BTreeMap<String, Rule>;

#[must_use = "this effect does nothing until it is run"]
pub fn directory<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(at) = Base::Configuration.ours().run(places);
    Ok(at.map(|path| path.join("wallpaper-rules")))
  }
}

fn path(name: &str, places: &mut impl Locations) -> io::Result<PathBuf> {
  let checked = Name::new(name).map_err(io::Error::other)?;
  let Ok(at) = directory().run(places);
  let directory =
    at.ok_or_else(|| io::Error::other("Console's configuration directory is unavailable"))?;

  let mut file = directory.join(&checked);
  file.as_mut_os_string().push(".toml");
  Ok(file)
}

const MAX_RULE_BYTES: u32 = 16 * 1024;

fn parse(at: &Path, files: &mut impl Reader) -> io::Result<Rule> {
  let bytes = console_core_atomic_writes::read_prefix(at, MAX_RULE_BYTES.within_limits_add(1))
    .run(files)?;
  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(bytes.len());

  match length.cmp(&MAX_RULE_BYTES) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Greater => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "wallpaper rule exceeds 16 KiB",
      ));
    }
  }

  let text = String::from_utf8(bytes).map_err(io::Error::other)?;
  toml::from_str(&text).map_err(io::Error::other)
}

fn read(at: &Path, files: &mut impl Reader) -> Result<Option<Rule>, Never> {
  Ok(match parse(at, files) {
    Ok(rule) => Some(rule),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => None,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("reading {}: {fault}", at.display());
        None
      }
    },
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn load<Dependency: WallpaperFiles>(
  name: &str,
) -> impl Effect<Option<Rule>, Never, Dependency> {
  move |wallpapers: &mut Dependency| match path(name, wallpapers.places()) {
    Ok(at) => read(&at, wallpapers.files()),
    Err(fault) => {
      console_core_logging::warn!("could not locate wallpaper rule for {name}: {fault}");
      Ok(None)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn save<'rule, Dependency: WallpaperFiles>(
  name: &'rule str,
  rule: &'rule Rule,
) -> impl Effect<(), io::Error, Dependency> + 'rule {
  move |wallpapers: &mut Dependency| {
    let at = path(name, wallpapers.places())?;
    let written = toml::to_string(rule).map_err(io::Error::other)?;

    console_core_atomic_writes::whole_with_folders(&at, written.as_bytes())
      .run(wallpapers.files())
      .map_err(io::Error::other)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn reset<Dependency: WallpaperFiles>(name: &str) -> impl Effect<(), io::Error, Dependency> {
  move |wallpapers: &mut Dependency| remove_rule(name, wallpapers)
}

fn remove_rule(name: &str, wallpapers: &mut impl WallpaperFiles) -> io::Result<()> {
  let at = path(name, wallpapers.places())?;

  match filesystem::remove_file(at).run(wallpapers.files()) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed<Dependency: WallpaperFiles>() -> impl Effect<Rules, Never, Dependency> {
  |wallpapers: &mut Dependency| list_rules(wallpapers)
}

fn rules_in(
  here: &std::path::Path,
  wallpapers: &mut impl WallpaperFiles,
  rules: &mut Rules,
) -> Result<(), Never> {
  match filesystem::read_directory(here).run(wallpapers.files()) {
    Ok(entries) => keep_rules(here, entries, wallpapers, rules),
    Err(fault) => {
      let Ok(()) = unread_rules(here, &fault);

      Ok(())
    }
  }
}

fn unread_rules(here: &std::path::Path, fault: &io::Error) -> Result<(), Never> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => Ok(()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("reading {}: {fault}", here.display());

      Ok(())
    }
  }
}

fn keep_rules(
  here: &std::path::Path,
  entries: filesystem::ReadDir,
  wallpapers: &mut impl WallpaperFiles,
  rules: &mut Rules,
) -> Result<(), Never> {
  for entry in entries {
    let Ok(()) = keep_rule(here, entry, wallpapers, rules);
  }

  Ok(())
}

fn keep_rule(
  here: &std::path::Path,
  found: io::Result<filesystem::DirectoryEntry>,
  wallpapers: &mut impl WallpaperFiles,
  rules: &mut Rules,
) -> Result<(), Never> {
  let entry = match found {
    Ok(entry_2) => entry_2,
    Err(fault) => {
      console_core_logging::warn!("reading {}: {fault}", here.display());

      return Ok(());
    }
  };

  store_rule(&entry, wallpapers, rules)
}

fn store_rule(
  entry: &filesystem::DirectoryEntry,
  wallpapers: &mut impl WallpaperFiles,
  rules: &mut Rules,
) -> Result<(), Never> {
  let Ok(candidate) = rule_name(entry);
  let name = match candidate {
    Some(name) => name,
    None => return Ok(()),
  };
  let Ok(picture) = place::picture(&name).run(wallpapers);

  match place::FileStatus::from(picture.is_some()) {
    place::FileStatus::File => insert_rule(entry, &name, wallpapers, rules),
    place::FileStatus::Other => Ok(()),
  }
}

fn rule_name(entry: &filesystem::DirectoryEntry) -> Result<Option<String>, Never> {
  let file = entry.file_name();

  Ok(
    file
      .to_str()
      .and_then(|file_2| file_2.strip_suffix(".toml"))
      .map(str::to_string),
  )
}

fn insert_rule(
  entry: &filesystem::DirectoryEntry,
  name: &str,
  wallpapers: &mut impl WallpaperFiles,
  rules: &mut Rules,
) -> Result<(), Never> {
  let Ok(rule) = read(&entry.path(), wallpapers.files());

  match rule {
    Some(rule_2) => {
      rules.insert(name.to_string(), rule_2);
    }
    None => {}
  }

  Ok(())
}

fn list_rules(wallpapers: &mut impl WallpaperFiles) -> Result<Rules, Never> {
  let Ok(directory) = directory().run(wallpapers.places());
  let mut rules = Rules::new();
  let here = match directory {
    Some(matched_directory) => matched_directory,
    ::core::option::Option::None => return Ok(rules),
  };
  let Ok(()) = rules_in(&here, wallpapers, &mut rules);

  Ok(rules)
}

pub fn pick<'a>(
  rules: &'a Rules,
  bundled: &'a [Picture],
  outside: &Outside,
  turn: Turn,
) -> Result<Option<&'a str>, Never> {
  let configured = rules.iter().flat_map(|(name, rule)| {
    let Ok(matched) = rule.specificity(outside);
    matched.map(|score| (name.as_str(), score))
  });
  let defaults = bundled
    .iter()
    .reject(|picture| rules.contains_key(&picture.name));
  let Ok(rotation) = choose::rotate(configured, turn);

  match rotation {
    Some(chosen) => Ok(Some(chosen)),
    None => {
      let Ok(fallback) = choose::choose_from(defaults.clone(), outside, turn);

      Ok(
        fallback
          .or_else(|| defaults.into_iter().next())
          .map(|picture| picture.name.as_str()),
      )
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::choose::Set;

  #[test]
  fn configured_pictures_match_across_categories_and_rotate_within_the_set()
  -> Result<(), toml::de::Error> {
    let outside = Outside {
      sky: Sky::Night,
      season: Season::Winter,
      moon: Moon::New,
      weather: Some(Weather::Rain),
    };
    let mut rule = Rule::default();
    let Ok(()) = rule.toggle(Category::Time, "night");
    let Ok(()) = rule.toggle(Category::Weather, "rain");
    let Ok(()) = rule.toggle(Category::Weather, "storm");
    let mut rules = Rules::from([
      ("one".to_string(), rule.clone()),
      ("two".to_string(), rule.clone()),
    ]);
    let Ok(()) = rule.toggle(Category::Weather, "rain");
    rules.insert("only-storm".to_string(), rule);
    let bundled: Set = toml::from_str("[[picture]]\nname = 'default'\nsays = 'Default'")?;

    assert_eq!(
      pick(&rules, &bundled.pictures, &outside, Turn(0)),
      Ok(Some("one"))
    );
    assert_eq!(
      pick(&rules, &bundled.pictures, &outside, Turn(1)),
      Ok(Some("two"))
    );

    let daytime = Outside {
      sky: Sky::Day,
      ..outside
    };
    assert_eq!(
      pick(&rules, &bundled.pictures, &daytime, Turn(0)),
      Ok(Some("default"))
    );
    let offline = Outside {
      weather: None,
      ..outside
    };
    assert_eq!(
      pick(&rules, &bundled.pictures, &offline, Turn(0)),
      Ok(Some("default"))
    );

    rules.insert("default".to_string(), Rule::default());
    assert_eq!(pick(&rules, &bundled.pictures, &daytime, Turn(0)), Ok(None));

    Ok(())
  }

  #[test]
  fn edited_rules_round_trip() -> Result<(), Box<dyn std::error::Error>> {
    let mut rule = Rule::default();
    let Ok(()) = rule.toggle(Category::Time, "day");
    let Ok(()) = rule.toggle(Category::Season, "spring");
    rule.automatic = false;

    let held = toml::to_string(&rule)?;

    let restored = toml::from_str::<Rule>(&held)?;
    assert_eq!(restored, rule);
    assert!(
      matches!(path("../pictures", &mut place::LocalPlaces), Err(fault) if fault.kind() == io::ErrorKind::Other)
    );

    Ok(())
  }
}
