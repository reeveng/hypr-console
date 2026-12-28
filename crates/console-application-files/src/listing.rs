//! A folder, in the order it is read and the words it is read in.

use std::borrow::Cow;
use std::path::Path;

use console_content_types::{MimeType, Table};
use console_core_atomic_writes::{Effect, Reader, filesystem};
use console_core_never::Never;
use console_core_number_conversion::{Float, whole_u64};

use crate::places::Is;
use crate::unzipping::{self, Packed};

const SMALLEST: (&str, u64) = ("B", 1);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
  pub name: String,
  location: Location,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Location {
  Directory,
  File { mime: Option<MimeType>, size: u64 },
}

impl Default for Entry {
  fn default() -> Self {
    Self {
      name: String::new(),
      location: Location::File {
        mime: None,
        size: 0,
      },
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn file_types<Files: Reader>() -> impl Effect<Table, Never, Files> {
  |files: &mut Files| {
    Ok(match Table::here().run(files) {
      Ok(kinds) => kinds,
      Err(fault) => {
        console_core_logging::warn!("nothing says what a file is: {fault}");

        Table::default()
      }
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read<'listing, Files: filesystem::FileSystem + Reader>(
  path: &'listing Path,
  types: Option<&'listing Table>,
) -> impl Effect<Vec<Entry>, Never, Files> {
  move |files: &mut Files| {
    let Ok(entries) = read_entries(path, types).run(files);

    sorted(entries)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read_entries<'listing, Files: filesystem::FileSystem + Reader>(
  path: &'listing Path,
  types: Option<&'listing Table>,
) -> impl Effect<Vec<Entry>, Never, Files> {
  move |files: &mut Files| {
    let children = match filesystem::read_directory(path).run(files) {
      Ok(children) => children,
      Err(_unreadable) => return Ok(Vec::new()),
    };
    let kinds = match types {
      Some(table) => Cow::Borrowed(table),
      None => {
        let Ok(table) = file_types().run(files);

        Cow::Owned(table)
      }
    };

    let mut entries = Vec::new();

    for child in children.flatten() {
      let Ok(entry) = read_entry(child, &kinds, files);

      entries.extend(entry);
    }

    Ok(entries)
  }
}

fn read_entry(
  child: filesystem::DirectoryEntry,
  kinds: &Table,
  files: &mut impl filesystem::FileSystem,
) -> Result<Option<Entry>, Never> {
  let at = child.path();
  let Ok(name) = shown_name(&child);

  match name {
    Some(name_2) => {
      let Ok(location) = located(&at, &name_2, kinds, files);

      Ok(Some(Entry {
        name: name_2,
        location,
      }))
    }
    None => Ok(None),
  }
}

fn shown_name(child: &filesystem::DirectoryEntry) -> Result<Option<String>, Never> {
  let name = match child.file_name().into_string() {
    Ok(name) => name,
    Err(_nontext) => {
      console_core_logging::warn!("{} cannot be shown as a file name", child.path().display());

      return Ok(None);
    }
  };
  let Ok(shown) = visibility(&name);

  match shown {
    Shown::No => Ok(None),
    Shown::Yes => Ok(Some(name)),
  }
}

fn located(
  at: &Path,
  name: &str,
  kinds: &Table,
  files: &mut impl filesystem::FileSystem,
) -> Result<Location, Never> {
  let (path_kind, size) = match filesystem::metadata(at).run(files) {
    Ok(metadata) => (Is::from(metadata.is_dir()), metadata.len()),
    Err(_unreadable) => (Is::AFile, 0),
  };

  Ok(match path_kind {
    Is::AFolder => Location::Directory,
    Is::AFile => {
      let Ok(detected) = kinds.mime(name);

      Location::File {
        mime: detected.cloned(),
        size,
      }
    }
  })
}

impl Entry {
  pub fn folder(name: &str) -> Result<Self, Never> {
    Ok(Self {
      name: name.to_string(),
      location: Location::Directory,
    })
  }

  pub fn file(name: &str, size: u64) -> Result<Self, Never> {
    Ok(Self {
      name: name.to_string(),
      location: Location::File { mime: None, size },
    })
  }

  pub fn of_mime(mut self, mime: MimeType) -> Result<Self, Never> {
    match &mut self.location {
      Location::Directory => {}
      Location::File { mime: stored, .. } => *stored = Some(mime),
    }

    Ok(self)
  }

  pub fn kind(&self) -> Result<Is, Never> {
    Ok(match &self.location {
      Location::Directory => Is::AFolder,
      Location::File { .. } => Is::AFile,
    })
  }

  pub fn mime(&self) -> Result<Option<&MimeType>, Never> {
    Ok(match &self.location {
      Location::Directory => None,
      Location::File { mime, .. } => mime.as_ref(),
    })
  }

  pub fn worth_a_picture(&self) -> Result<Worth, Never> {
    match self.mime() {
      Ok(Some(mime)) => Worth::of_mime(mime),
      Ok(None) => Ok(Worth::ItsNameAlone),
    }
  }

  pub fn an_archive(&self) -> Result<Packed, Never> {
    match self.mime() {
      Ok(Some(mime)) => unzipping::packed(mime),
      Ok(None) => Ok(Packed::NotOne),
    }
  }

  pub fn a_picture(&self) -> Result<Still, Never> {
    let Ok(found) = self.mime();

    Ok(Still::from(
      found.is_some_and(|mime| mime.family() == Ok("image")),
    ))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
  APicture,
  ItsNameAlone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Still {
  APicture,
  NotOne,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
  Retained,
  Spared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
  Yes,
  No,
}

impl Worth {
  pub fn of_mime(mime: &MimeType) -> Result<Self, Never> {
    Ok(match mime.family() {
      Ok("image" | "video") => Self::APicture,
      Ok(_family) => Self::ItsNameAlone,
    })
  }
}

impl From<bool> for Still {
  fn from(image: bool) -> Self {
    match image {
      true => Self::APicture,
      false => Self::NotOne,
    }
  }
}

pub fn wants_room(things: &[Entry]) -> Result<Room, Never> {
  for thing in things {
    let worth = thing.worth_a_picture()?;

    let Ok(location) = thing.kind();

    match (location, worth) {
      (Is::AFolder, _) | (Is::AFile, Worth::APicture) => return Ok(Room::Retained),
      (Is::AFile, Worth::ItsNameAlone) => {}
    }
  }

  Ok(Room::Spared)
}

pub fn visibility(name: &str) -> Result<Shown, Never> {
  use console_core_file_names::privacy::Visibility;
  let Ok(visible) = Visibility::of(name.as_bytes());
  Ok(match visible {
    Visibility::Hidden => Shown::No,
    Visibility::Visible => Shown::Yes,
  })
}

pub fn sorted(mut things: Vec<Entry>) -> Result<Vec<Entry>, Never> {
  things.sort_by_cached_key(|entry| {
    let is_file = matches!(&entry.location, Location::File { .. });

    (is_file, entry.name.to_lowercase())
  });

  Ok(things)
}

pub fn aside(entry: &Entry) -> Result<String, Never> {
  match &entry.location {
    Location::Directory => Ok(String::new()),
    Location::File { size, .. } => format_size(*size),
  }
}

const UNITS: [(&str, u64); 4] = [("B", 1), ("KB", 1 << 10), ("MB", 1 << 20), ("GB", 1 << 30)];

pub fn format_size(bytes: u64) -> Result<String, Never> {
  let found = UNITS
    .iter()
    .rev()
    .find(|(_, worth)| bytes >= *worth)
    .copied()
    .or_else(|| UNITS.first().copied());

  let (unit, worth) = match found {
    Some(both) => both,
    None => SMALLEST,
  };
  let Ok(many) = bytes.float();
  let Ok(each) = worth.float();

  let much = many / each;

  let Ok(whole) = whole_u64(much);

  Ok(match (unit, much.partial_cmp(&10.0)) {
    ("B", _) | (_, Some(core::cmp::Ordering::Equal | core::cmp::Ordering::Greater)) => {
      format!("{whole} {unit}")
    }
    (_, Some(core::cmp::Ordering::Less) | None) => format!("{much:.1} {unit}"),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn names(things: &[Entry]) -> Result<Vec<&str>, Never> {
    Ok(things.iter().map(|thing| thing.name.as_str()).collect())
  }

  fn folder(name: &str) -> Result<Entry, Never> {
    let Ok(entry) = Entry::folder(name);

    Ok(entry)
  }

  fn file(name: &str, size: u64) -> Result<Entry, Never> {
    let Ok(entry) = Entry::file(name, size);

    Ok(entry)
  }

  fn of_kind(entry: Entry, kind: &str) -> Result<Entry, Never> {
    match MimeType::parse(kind) {
      Ok(Some(mime)) => entry.of_mime(mime),
      Ok(None) => Ok(entry),
    }
  }

  fn in_order(things: Vec<Entry>) -> Result<Vec<Entry>, Never> {
    let Ok(things_2) = sorted(things);

    Ok(things_2)
  }

  #[test]
  fn folders_come_before_files_however_they_are_named() {
    let Ok(zebra) = folder("zebra");
    let Ok(aardvark) = folder("aardvark");
    let Ok(apple_txt) = file("apple.txt", 10);
    let Ok(banana_txt) = file("banana.txt", 10);

    let Ok(things) = in_order(vec![apple_txt, zebra, banana_txt, aardvark]);

    let Ok(names) = names(&things);

    assert_eq!(names, ["aardvark", "zebra", "apple.txt", "banana.txt"]);
  }

  #[test]
  fn a_name_sorts_where_it_reads_rather_than_where_its_capitals_put_it() {
    let Ok(banana) = file("banana", 1);
    let Ok(apple) = file("Apple", 1);
    let Ok(cherry) = file("cherry", 1);
    let Ok(things) = in_order(vec![banana, apple, cherry]);
    let Ok(names) = names(&things);

    assert_eq!(names, ["Apple", "banana", "cherry"]);
  }

  #[test]
  fn names_that_fold_to_the_same_letters_keep_their_relative_order() {
    let Ok(lower) = file("éclair", 1);
    let Ok(upper) = file("ÉCLAIR", 1);
    let Ok(other) = file("Apple", 1);
    let Ok(things) = in_order(vec![lower, upper, other]);
    let Ok(names) = names(&things);

    assert_eq!(names, ["Apple", "éclair", "ÉCLAIR"]);
  }

  #[test]
  fn what_a_program_keeps_for_itself_is_not_shown() {
    assert_eq!(visibility(".config"), Ok(Shown::No));
    assert_eq!(visibility(".bashrc"), Ok(Shown::No));
    assert_eq!(visibility("holiday.jpg"), Ok(Shown::Yes));
  }

  #[test]
  fn a_size_is_said_in_the_largest_unit_it_fills() {
    assert_eq!(format_size(0), Ok("0 B".to_string()));
    assert_eq!(format_size(824), Ok("824 B".to_string()));
    assert_eq!(format_size(1024), Ok("1.0 KB".to_string()));
    assert_eq!(format_size(4_399_104), Ok("4.2 MB".to_string()));
    assert_eq!(format_size(3_221_225_472), Ok("3.0 GB".to_string()));
  }

  #[test]
  fn a_big_number_loses_the_decimal_no_one_reads() {
    assert_eq!(format_size(451_936_256), Ok("431 MB".to_string()));
    assert_eq!(format_size(9_437_184), Ok("9.0 MB".to_string()));
  }

  #[test]
  fn a_photograph_and_a_film_are_worth_a_picture_and_nothing_else_is() {
    let Ok(beach_jpg) = file("beach.jpg", 1);
    let Ok(photograph) = of_kind(beach_jpg, "image/jpeg");

    assert_eq!(photograph.worth_a_picture(), Ok(Worth::APicture),);

    let Ok(holiday_mp4) = file("holiday.mp4", 1);
    let Ok(film) = of_kind(holiday_mp4, "video/mp4");

    assert_eq!(film.worth_a_picture(), Ok(Worth::APicture),);

    let Ok(notes_txt) = file("notes.txt", 1);
    let Ok(text) = of_kind(notes_txt, "text/plain");

    assert_eq!(text.worth_a_picture(), Ok(Worth::ItsNameAlone),);

    let Ok(holiday) = folder("Holiday");
    let Ok(folder) = of_kind(holiday, "inode/directory");

    assert_eq!(folder.worth_a_picture(), Ok(Worth::ItsNameAlone),);
  }

  #[test]
  fn one_thing_worth_drawing_gives_the_whole_listing_room_for_it() {
    let Ok(beach_jpg) = file("beach.jpg", 1);
    let Ok(photo) = of_kind(beach_jpg, "image/jpeg");
    let Ok(notes_txt) = file("notes.txt", 1);
    let Ok(notes) = of_kind(notes_txt, "text/plain");
    let Ok(holiday) = folder("Holiday");

    assert_eq!(wants_room(&[holiday, photo]), Ok(Room::Retained));

    let Ok(folder) = folder("Holiday");

    assert_eq!(wants_room(&[folder, notes.clone()]), Ok(Room::Retained));
    assert_eq!(wants_room(&[notes]), Ok(Room::Spared));
    assert_eq!(wants_room(&[]), Ok(Room::Spared));
  }

  #[test]
  fn a_folder_says_nothing_beside_itself_and_a_file_says_its_size() {
    let Ok(pictures) = folder("Pictures");

    assert_eq!(aside(&pictures), Ok(String::new()));

    let Ok(holiday_jpg) = file("holiday.jpg", 1024);

    assert_eq!(aside(&holiday_jpg), Ok("1.0 KB".to_string()));
  }
}
