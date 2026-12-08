//! A folder, in the order it is read and the words it is read in.

use std::path::Path;

use console_content_types::Table;
use console_core_atomic_writes::{Effect, Reader, filesystem};
use console_core_never::Never;
use console_core_number_conversion::{Float, whole_u64};

use crate::places::Is;
use crate::unzipping::{self, Packed};

const SMALLEST: (&str, u64) = ("B", 1);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
  pub name: String,
  pub folder: bool,
  pub kind: String,
  pub size: u64,
}

#[must_use]
pub(crate) fn read<Files: filesystem::FileSystem + Reader>(
  path: &Path,
) -> impl Effect<Vec<Entry>, Never, Files> {
  move |files: &mut Files| {
    let children = match filesystem::read_directory(path).run(files) {
      Ok(children) => children,
      Err(_unreadable) => return Ok(Vec::new()),
    };
    let kinds = match Table::here().run(files) {
      Ok(kinds) => kinds,
      Err(fault) => {
        console_core_logging::warn!("nothing says what a file is: {fault}");

        Table::default()
      }
    };

    let mut entries = Vec::new();

    for child in children.flatten() {
      let Ok(entry) = read_entry(child, &kinds, files);

      entries.extend(entry);
    }

    sorted(entries)
  }
}

fn read_entry(
  child: filesystem::DirectoryEntry,
  kinds: &Table,
  files: &mut impl filesystem::FileSystem,
) -> Result<Option<Entry>, Never> {
  let at = child.path();
  let name = match child.file_name().into_string() {
    Ok(name) => name,
    Err(_nontext) => {
      console_core_logging::warn!("{} cannot be shown as a file name", at.display());

      return Ok(None);
    }
  };

  let Ok(shown) = visibility(&name);

  match shown {
    Shown::No => return Ok(None),
    Shown::Yes => {}
  }

  let (location, size) = match filesystem::metadata(&at).run(files) {
    Ok(metadata) => (Is::from(metadata.is_dir()), metadata.len()),
    Err(_unreadable) => (Is::AFile, 0),
  };
  let kind = match location {
    Is::AFolder => String::new(),
    Is::AFile => {
      let Ok(kind) = console_content_types::of(kinds, &at);

      kind
    }
  };

  Ok(Some(Entry {
    name,
    folder: location == Is::AFolder,
    kind,
    size,
  }))
}

impl Entry {
  pub fn folder(name: &str) -> Result<Self, Never> {
    Ok(Entry {
      name: name.to_string(),
      folder: true,
      kind: String::new(),
      size: 0,
    })
  }

  pub fn file(name: &str, size: u64) -> Result<Self, Never> {
    Ok(Entry {
      name: name.to_string(),
      folder: false,
      kind: String::new(),
      size,
    })
  }

  pub fn of_kind(mut self, kind: &str) -> Result<Self, Never> {
    self.kind = kind.to_string();

    Ok(self)
  }

  pub fn worth_a_picture(&self) -> Result<Worth, Never> {
    let drawn =
      !self.folder && (self.kind.starts_with("image/") || self.kind.starts_with("video/"));

    Ok(Worth::from(drawn))
  }

  pub fn an_archive(&self) -> Result<Packed, Never> {
    let Ok(packed) = unzipping::packed(&self.kind);

    Ok(match Is::from(self.folder) {
      Is::AFolder => Packed::NotOne,
      Is::AFile => packed,
    })
  }

  pub fn a_picture(&self) -> Result<Still, Never> {
    Ok(Still::from(!self.folder && self.kind.starts_with("image/")))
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

impl From<bool> for Worth {
  fn from(pictured: bool) -> Self {
    match pictured {
      true => Self::APicture,
      false => Self::ItsNameAlone,
    }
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

    match (Is::from(thing.folder), worth) {
      (Is::AFolder, _) | (Is::AFile, Worth::APicture) => return Ok(Room::Retained),
      (Is::AFile, Worth::ItsNameAlone) => {}
    }
  }

  Ok(Room::Spared)
}

pub fn visibility(name: &str) -> Result<Shown, Never> {
  Ok(match name.as_bytes() {
    [b'.', ..] => Shown::No,
    _visible => Shown::Yes,
  })
}

pub fn sorted(mut things: Vec<Entry>) -> Result<Vec<Entry>, Never> {
  things.sort_by(|one, other| {
    other
      .folder
      .cmp(&one.folder)
      .then_with(|| one.name.to_lowercase().cmp(&other.name.to_lowercase()))
  });

  Ok(things)
}

pub fn aside(entry: &Entry) -> Result<String, Never> {
  match Is::from(entry.folder) {
    Is::AFolder => Ok(String::new()),
    Is::AFile => format_size(entry.size),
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
    let Ok(entry_2) = entry.of_kind(kind);

    Ok(entry_2)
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
