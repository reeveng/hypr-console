//! Which tabs there are, and the order the shoulders walk them in.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;

use crate::paths::{self, ChildName, InvalidName, RelativePath};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
  pub title: String,
  pub path: PathBuf,
}

impl Place {
  pub fn new(title: &str, path: PathBuf) -> Result<Self, Never> {
    Ok(Place {
      title: title.to_string(),
      path,
    })
  }
}

pub const WANTED: [&str; 6] = [
  "Home",
  "Documents",
  "Downloads",
  "Music",
  "Pictures",
  "Videos",
];

pub fn wanted_at(home: &Path, said: &[(&str, Option<PathBuf>)]) -> Result<Vec<Place>, Never> {
  let mut places: Vec<Place> = Vec::new();

  for (title, path) in said {
    let path_3 = match path.clone() {
      Some(path_2) => path_2,
      None => {
        let child = match ChildName::new(title) {
          Ok(child) => child,
          Err(InvalidName) => continue,
        };

        home.join(child)
      }
    };
    let place = Place::new(title, path_3)?;

    places.push(place);
  }

  Ok(places)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Leading {
  pub place: u32,
  pub steps: Vec<String>,
  pub stand_on: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
  AFolder,
  AFile,
}

impl From<bool> for Is {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::AFolder,
      false => Self::AFile,
    }
  }
}

pub fn leading_to(places: &[Place], path: &Path, folder: Is) -> Result<Option<Leading>, Never> {
  let (into, stand_on) = match folder {
    Is::AFolder => (path.to_path_buf(), None),
    Is::AFile => {
      let holding = match path.parent() {
        Some(holding) => holding,
        None => return Ok(None),
      };

      let named = match path.file_name().and_then(OsStr::to_str) {
        Some(named) => named.to_owned(),
        None => return Ok(None),
      };

      (holding.to_path_buf(), Some(named))
    }
  };

  let under = (0_u32..)
    .zip(places)
    .filter_map(|(at, place)| {
      let within = match into.strip_prefix(&place.path) {
        Ok(within) => within,
        Err(_outside_the_folder) => return None,
      };

      Some((at, place, within))
    })
    .max_by_key(|(_, place, _)| place.path.components().count());

  let (place, within) = match under {
    Some((place, _, within)) => (place, within),
    None => return Ok(None),
  };

  let relative = match RelativePath::new(within) {
    Ok(relative) => relative,
    Err(InvalidName) => return Ok(None),
  };
  let steps = relative
    .as_ref()
    .components()
    .map(|step| step.as_os_str().to_str().map(str::to_owned))
    .collect::<Option<Vec<_>>>();

  Ok(steps.map(|hops| Leading {
    place,
    steps: hops,
    stand_on,
  }))
}

pub const PLUGGED_IN: [&str; 3] = ["/run/media", "/media", "/mnt"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Mount {
  pub id: u64,
  pub place: Place,
}

pub(crate) enum MountChange {
  Unchanged,
  Modified,
}

impl From<bool> for MountChange {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Modified,
      false => Self::Unchanged,
    }
  }
}

pub(crate) fn mounted(said: &[u8]) -> Result<Vec<Mount>, Never> {
  use std::collections::BTreeMap;

  let mut paths = BTreeMap::new();

  for (line_index, line) in said.split(|byte| *byte == b'\n').enumerate() {
    let Ok(position) = console_core_number_conversion::fixed_index(line_index);
    let mut fields = line.split(|byte| *byte == b' ');
    let first = match fields.next() {
      Some([]) | None => continue,
      Some(field) => field,
    };
    let written = match std::str::from_utf8(first) {
      Ok(value) => value,
      Err(fault) => {
        console_core_logging::warn!("Files: invalid mount table ID encoding: {fault}");
        continue;
      }
    };
    let id = match written.parse() {
      Ok(value) => value,
      Err(fault) => {
        console_core_logging::warn!("Files: invalid mount table ID: {fault}");
        continue;
      }
    };
    let location = match fields.nth(3) {
      Some(path) => path,
      None => continue,
    };
    let Ok(removable_mount) = removable(location);

    match removable_mount {
      Some(place) => {
        let _ = paths.insert(place.path.clone(), (position, Mount { id, place }));
      }
      None => {}
    }
  }

  let mut mounted: Vec<_> = paths.into_values().collect();
  mounted.sort_by_key(|(position, _)| *position);

  Ok(mounted.into_iter().map(|(_, mount)| mount).collect())
}

fn removable(location: &[u8]) -> Result<Option<Place>, Never> {
  let Ok(decoded) = unescaped(location);
  let at = PathBuf::from(decoded);
  let under = PLUGGED_IN
    .iter()
    .any(|root| at.starts_with(root) && at != Path::new(root));

  Ok(under.then(|| {
    let Ok(title) = paths::display_name(&at);
    let Ok(place) = Place::new(&title, at);
    place
  }))
}

fn unescaped(said: &[u8]) -> Result<OsString, Never> {
  let unescaped = iterate((said, Vec::new()), |(rest, mut written)| {
    let (before, after) = match rest
      .iter()
      .position(|byte| *byte == b'\\')
      .and_then(|at| rest.split_at_checked(at))
    {
      Some((before, [b'\\', after @ ..])) => (before, after),
      Some(_) | None => {
        written.extend_from_slice(rest);

        return Ok(Step::Halt(written));
      }
    };

    written.extend_from_slice(before);

    let read = match after.get(..3) {
      Some([b'0', b'4', b'0']) => Some(b' '),
      Some([b'0', b'1', b'1']) => Some(b'\t'),
      Some([b'0', b'1', b'2']) => Some(b'\n'),
      Some([b'1', b'3', b'4']) => Some(b'\\'),
      Some(_) => None,
      None => None,
    };

    let rest_3 = match read {
      Some(byte) => {
        written.push(byte);

        match after.get(3..) {
          Some(rest_2) => rest_2,
          None => &[],
        }
      }
      None => {
        written.push(b'\\');

        after
      }
    };

    Ok(Step::Again((rest_3, written)))
  });

  Ok(match unescaped {
    Ok(unescaped_2) => OsString::from_vec(unescaped_2),
    Err(Endless) => OsString::from_vec(said.to_vec()),
  })
}

pub fn existing(places: Vec<Place>, there: impl Fn(&Path) -> bool) -> Result<Vec<Place>, Never> {
  Ok(
    places
      .into_iter()
      .filter(|place| there(&place.path))
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;
  use std::path::Path;

  const HOME: &str = "/home/ada";

  fn titles(places: &[Place]) -> Result<Vec<&str>, Never> {
    Ok(places.iter().map(|place| place.title.as_str()).collect())
  }

  fn two_places() -> Result<Vec<Place>, Never> {
    let Ok(home) = Place::new("Home", PathBuf::from(HOME));
    let Ok(music) = Place::new("Music", Path::new(HOME).join("Music"));

    Ok(vec![home, music])
  }

  #[test]
  fn a_place_that_is_not_there_is_not_a_tab() {
    let Ok(places) = wanted_at(
      Path::new(HOME),
      &[
        ("Home", Some(PathBuf::from("/home/ada"))),
        ("Documents", Some(PathBuf::from("/home/ada/Documents"))),
        ("Pictures", Some(PathBuf::from("/home/ada/Pictures"))),
      ],
    );
    let Ok(kept) = existing(places, |path| path != Path::new("/home/ada/Documents"));
    let Ok(titles) = titles(&kept);

    assert_eq!(titles, ["Home", "Pictures"]);
  }

  #[test]
  fn the_tabs_come_out_in_the_order_they_were_asked_for() {
    let said: Vec<(&str, Option<PathBuf>)> = WANTED
      .iter()
      .map(|title| (*title, Some(PathBuf::from(HOME))))
      .collect();
    let Ok(wanted) = wanted_at(Path::new(HOME), &said);
    let Ok(places) = existing(wanted, |_| true);
    let Ok(titles) = titles(&places);

    assert_eq!(titles, WANTED);
  }

  #[test]
  fn a_place_the_machine_says_nothing_about_is_looked_for_under_its_own_name()
  -> Result<(), Box<dyn Error>> {
    let Ok(places) = wanted_at(
      Path::new(HOME),
      &[
        ("Downloads", Some(PathBuf::from("/data/downloads"))),
        ("Pictures", None),
      ],
    );
    let [downloads, pictures] = places.first_chunk::<2>().ok_or("two places")?;

    assert_eq!(downloads.path, Path::new("/data/downloads"));
    assert_eq!(pictures.path, Path::new("/home/ada/Pictures"));

    Ok(())
  }

  #[test]
  fn home_is_the_first_of_them() {
    assert_eq!(WANTED.first(), Some(&"Home"));
  }

  #[test]
  fn the_rest_are_in_the_alphabet_everyone_already_knows() -> Result<(), Box<dyn Error>> {
    let (_home, rest) = WANTED.split_first().ok_or("a first place")?;
    let mut sorted = rest.to_vec();

    sorted.sort_by_key(|title| title.to_lowercase());

    assert_eq!(sorted, rest);

    Ok(())
  }

  #[test]
  fn a_path_arrives_in_the_most_particular_place_that_holds_it() -> Result<(), Box<dyn Error>> {
    let song = Path::new(HOME).join("Music/Nujabes/aruarian dance.mp3");
    let Ok(two_places) = two_places();
    let Ok(leading) = leading_to(&two_places, &song, Is::AFile);
    let leading_2 = leading.ok_or("the way to it")?;

    assert_eq!(leading_2.place, 1);
    assert_eq!(leading_2.steps, ["Nujabes"]);
    assert_eq!(leading_2.stand_on.as_deref(), Some("aruarian dance.mp3"));

    Ok(())
  }

  #[test]
  fn a_thing_at_the_top_of_a_place_is_a_walk_of_no_steps() -> Result<(), Box<dyn Error>> {
    let song = Path::new(HOME).join("Music/505.opus");
    let Ok(two_places) = two_places();
    let Ok(leading) = leading_to(&two_places, &song, Is::AFile);
    let arrived = leading.ok_or("the way to it")?;

    assert_eq!(arrived.place, 1);
    assert!(arrived.steps.is_empty());
    assert_eq!(arrived.stand_on.as_deref(), Some("505.opus"));

    Ok(())
  }

  #[test]
  fn a_folder_is_the_place_arrived_at_rather_than_the_row_stood_on() -> Result<(), Box<dyn Error>>
  {
    let Ok(two_places) = two_places();
    let Ok(leading) = leading_to(
      &two_places,
      &Path::new(HOME).join("Music/Nujabes"),
      Is::AFolder,
    );
    let leading_2 = leading.ok_or("the way")?;

    assert_eq!(leading_2.steps, ["Nujabes"]);
    assert_eq!(leading_2.stand_on, None);

    Ok(())
  }

  #[test]
  fn what_is_plugged_in_is_what_is_mounted_where_a_stick_lands() {
    let held = concat!(
      "30 1 259:2 / / rw - btrfs /dev/nvme0n1p2 rw\n",
      "31 30 0:23 / /run rw - tmpfs tmpfs rw\n",
      "32 31 8:1 / /run/media/someone/Field\\040Notes rw - vfat /dev/sda1 rw\n",
      "33 30 8:17 / /mnt/films rw - ext4 /dev/sdb1 rw\n",
    );

    let Ok(mounts) = mounted(held.as_bytes());
    let places: Vec<_> = mounts.iter().map(|mount| mount.place.clone()).collect();
    let Ok(titles) = titles(&places);

    assert_eq!(titles, ["Field Notes", "films"]);
    assert_eq!(
      places.first().map(|place| place.path.clone()),
      Some(PathBuf::from("/run/media/someone/Field Notes"))
    );
    assert_eq!(mounts.first().map(|mount| mount.id), Some(32));
  }

  #[test]
  fn the_root_of_where_sticks_land_is_not_itself_a_stick() {
    let Ok(places) = mounted(b"31 30 0:23 / /run/media rw - tmpfs tmpfs rw\n");

    assert!(places.is_empty());
  }

  #[test]
  fn a_path_under_none_of_the_places_leads_nowhere() {
    let Ok(two_places) = two_places();

    assert_eq!(
      leading_to(&two_places, Path::new("/etc/fstab"), Is::AFile),
      Ok(None)
    );
    assert_eq!(
      leading_to(&two_places, Path::new("/"), Is::AFolder),
      Ok(None)
    );
  }
}
