//! Bounds for the persisted wallpaper table and selection.

use std::fmt;
use std::marker::PhantomData;

use console_core_never::Never;
use serde::de::{self, Error, IgnoredAny, SeqAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize};

use crate::choose::{Picture, Selection, Set, Wanted};
use crate::grade::Grade;
use crate::place::{InvalidName, Name};
use crate::render::Stir;

const TEXT_BYTES: u32 = 16_384;
const TAGS: u32 = 64;
const PICTURES: u32 = 1_024;

#[derive(Default)]
struct Text(String);

impl<'de> Deserialize<'de> for Text {
  fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let value = String::deserialize(deserializer)?;
    let length = u32::try_from(value.len()).map_err(D::Error::custom)?;

    match length.cmp(&TEXT_BYTES) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Ok(Self(value)),
      std::cmp::Ordering::Greater => Err(D::Error::custom("wallpaper text exceeds 16384 bytes")),
    }
  }
}

struct Bounded<T, const LIMIT: u32>(Vec<T>);

impl<T, const LIMIT: u32> Default for Bounded<T, LIMIT> {
  fn default() -> Self {
    Self(Vec::new())
  }
}

impl<'de, T: Deserialize<'de>, const LIMIT: u32> Deserialize<'de> for Bounded<T, LIMIT> {
  fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    deserializer
      .deserialize_seq(Entries::<T, LIMIT>(PhantomData))
      .map(Self)
  }
}

struct Entries<T, const LIMIT: u32>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const LIMIT: u32> Visitor<'de> for Entries<T, LIMIT> {
  type Value = Vec<T>;

  fn expecting(&self, into: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(into, "at most {LIMIT} wallpaper entries")
  }

  fn visit_seq<A: SeqAccess<'de>>(self, mut source: A) -> Result<Self::Value, A::Error> {
    let entries = take_entries::<A, T, LIMIT>(&mut source)?;

    match entries {
      Taken::Done(read) => Ok(read),
      Taken::Full(read) => reject_extra::<A, T, LIMIT>(&mut source, read),
    }
  }
}

enum Taken<T> {
  Done(Vec<T>),
  Full(Vec<T>),
}

fn take_entries<'de, A, T, const LIMIT: u32>(source: &mut A) -> Result<Taken<T>, A::Error>
where
  A: SeqAccess<'de>,
  T: Deserialize<'de>,
{
  let mut read = Vec::new();

  for _ in 0..LIMIT {
    let item = source.next_element()?;

    match item {
      Some(value) => read.push(value),
      None => return Ok(Taken::Done(read)),
    }
  }

  Ok(Taken::Full(read))
}

fn reject_extra<'de, A, T, const LIMIT: u32>(
  source: &mut A,
  read: Vec<T>,
) -> Result<Vec<T>, A::Error>
where
  A: SeqAccess<'de>,
{
  let extra = source.next_element::<IgnoredAny>()?;

  match extra {
    Some(_extra) => Err(A::Error::custom(format!(
      "more than {LIMIT} wallpaper entries"
    ))),
    None => Ok(read),
  }
}

type Tags = Bounded<Text, TAGS>;

fn strings(tags: Tags) -> Result<Vec<String>, Never> {
  Ok(tags.0.into_iter().map(|Text(value)| value).collect())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PictureFields {
  name: Text,
  says: Text,
  #[serde(default)]
  by: Text,
  #[serde(default)]
  from: Text,
  #[serde(default)]
  sha256: Text,
  #[serde(default)]
  grade: Option<Grade>,
  #[serde(default)]
  sky: Tags,
  #[serde(default)]
  weather: Tags,
  #[serde(default)]
  season: Tags,
  #[serde(default)]
  moon: Tags,
}

impl<'de> Deserialize<'de> for Picture {
  fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let fields = PictureFields::deserialize(deserializer)?;
    let _checked = Name::new(&fields.name.0).map_err(D::Error::custom)?;
    let Ok(sky) = strings(fields.sky);
    let Ok(weather) = strings(fields.weather);
    let Ok(season) = strings(fields.season);
    let Ok(moon) = strings(fields.moon);

    Ok(Self {
      name: fields.name.0,
      says: fields.says.0,
      by: fields.by.0,
      from: fields.from.0,
      sha256: fields.sha256.0,
      grade: fields.grade,
      sky,
      weather,
      season,
      moon,
    })
  }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFields {
  #[serde(default)]
  stir: Stir,
  #[serde(default, rename = "picture")]
  pictures: Bounded<Picture, PICTURES>,
}

impl<'de> Deserialize<'de> for Set {
  fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let fields = SetFields::deserialize(deserializer)?;

    Ok(Self {
      stir: fields.stir,
      pictures: fields.pictures.0,
    })
  }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WantedFields {
  follow: SelectionPreference,
  picture: Text,
  #[serde(default)]
  scene: Option<Text>,
}

#[derive(Deserialize)]
#[serde(from = "bool")]
enum SelectionPreference {
  Follow,
  Pin,
}

impl From<bool> for SelectionPreference {
  fn from(follow: bool) -> Self {
    match follow {
      true => Self::Follow,
      false => Self::Pin,
    }
  }
}

impl<'de> Deserialize<'de> for Wanted {
  fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let fields = WantedFields::deserialize(deserializer)?;
    check_picture(&fields.picture.0).map_err(D::Error::custom)?;
    let scene = scene_name(fields.scene).map_err(D::Error::custom)?;
    let Ok(selection) = selection_of(fields.follow, scene);

    Ok(Self {
      selection,
      picture: fields.picture.0,
    })
  }
}

fn check_picture(name: &str) -> Result<(), InvalidName> {
  match name {
    "" => Ok(()),
    named => Name::new(named).map(|_| ()),
  }
}

fn scene_name(scene: Option<Text>) -> Result<Option<String>, InvalidName> {
  match scene {
    Some(Text(name)) => {
      let _checked = Name::new(&name)?;

      Ok(Some(name))
    }
    None => Ok(None),
  }
}

fn selection_of(follow: SelectionPreference, scene: Option<String>) -> Result<Selection, Never> {
  Ok(match (follow, scene) {
    (SelectionPreference::Follow, _) => Selection::Following,
    (SelectionPreference::Pin, Some(name)) => Selection::Live(name),
    (SelectionPreference::Pin, None) => Selection::Still,
  })
}

impl Serialize for Wanted {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    let Ok(scene) = self.scene();
    let Ok(count) = field_count(self);
    let Ok(length) = console_core_number_conversion::index(count);
    let mut fields = serializer.serialize_struct("Wanted", length)?;
    write_wanted::<S>(&mut fields, self, scene)?;

    fields.end()
  }
}

fn field_count(wanted: &Wanted) -> Result<u8, Never> {
  Ok(match wanted.selection {
    Selection::Live(_) => 3,
    Selection::Following | Selection::Still => 2,
  })
}

fn write_wanted<S: serde::Serializer>(
  fields: &mut <S as serde::Serializer>::SerializeStruct,
  wanted: &Wanted,
  scene: Option<&str>,
) -> Result<(), S::Error> {
  fields.serialize_field("follow", &matches!(wanted.selection, Selection::Following))?;
  fields.serialize_field("picture", &wanted.picture)?;
  write_scene::<S>(fields, scene)?;

  Ok(())
}

fn write_scene<S: serde::Serializer>(
  fields: &mut <S as serde::Serializer>::SerializeStruct,
  scene: Option<&str>,
) -> Result<(), S::Error> {
  match scene {
    Some(name) => fields.serialize_field("scene", name),
    None => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_table_refuses_unknown_fields_and_names_that_climb() {
    let unknown = toml::from_str::<Set>("[stir]\nextra = 1\n");
    let wrong_name =
      toml::from_str::<Set>("[[picture]]\nname = '../outside'\nsays = 'Outside'\n");

    assert!(matches!(unknown, Err(_unknown)));
    assert!(matches!(wrong_name, Err(_invalid)));
  }

  #[test]
  fn a_live_selection_keeps_its_fallback_and_round_trips() {
    let Ok(wanted) = Wanted::read("follow = false\npicture = 'river'\nscene = 'seascape'\n");
    let Ok(stored) = wanted.serialize();

    assert_eq!(wanted.picture, "river");
    assert_eq!(wanted.scene(), Ok(Some("seascape")));
    assert_eq!(Wanted::read(&stored), Ok(wanted));
  }

  #[test]
  fn a_live_selection_cannot_name_an_executable_outside_its_directory() {
    let invalid =
      toml::from_str::<Wanted>("follow = false\npicture = ''\nscene = '../program'\n");

    assert!(matches!(invalid, Err(_invalid_name)));
  }

  #[test]
  fn a_list_of_weather_tags_is_bounded_during_decoding() {
    let mut table = String::from("[[picture]]\nname = 'river'\nsays = 'River'\nweather = [");

    for _ in 0..=TAGS {
      table.push_str("'rain',");
    }

    table.push(']');
    let read = toml::from_str::<Set>(&table);

    assert!(matches!(read, Err(_too_many_tags)));
  }
}
