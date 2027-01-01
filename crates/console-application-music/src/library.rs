//! What is in the music folder, as the panel browses it.
//!
//! Which folder that is, and what counts as a song, are not decided here. The
//! player owns both, because a kind that plays and cannot be listed -- or is
//! listed and will not play -- is one disagreement wearing two faces, and a
//! download saving a song asks the same folder without drawing a panel.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::Effect;
use console_operating_system_atomic_writes::filesystem::{self, DirectoryEntry, FileSystem};
use console_core_never::Never;

pub use console_music_library::library::{
  KINDS, Playable, config_path, folder, folder_under, playable, said_in,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thing {
  pub name: String,
  pub path: PathBuf,
  pub folder: bool,
}

#[must_use = "this effect does nothing until it is run"]
pub fn things<Files: FileSystem>(folder: &Path) -> impl Effect<Vec<Thing>, Never, Files> {
  move |files: &mut Files| read_folder(folder, files)
}

fn read_folder(folder: &Path, files: &mut impl FileSystem) -> Result<Vec<Thing>, Never> {
  let reading = match filesystem::read_directory(folder).run(files) {
    Ok(reading) => reading,
    Err(_unreadable) => return Ok(Vec::new()),
  };

  let mut things: Vec<Thing> = Vec::new();

  for entry in reading.flatten() {
    let Ok(about) = about(&entry, files);

    match about {
      Some(thing) => things.push(thing),
      None => {}
    }
  }

  things.sort_by_cached_key(|thing| (!thing.folder, thing.name.to_lowercase()));

  Ok(things)
}

fn about(entry: &DirectoryEntry, files: &mut impl FileSystem) -> Result<Option<Thing>, Never> {
  let native_name = entry.file_name();
  let called = match native_name.as_encoded_bytes() {
    [b'.', ..] => return Ok(None),
    _ => native_name,
  };

  let file_type = match entry.file_type() {
    Ok(file_type) => file_type,
    Err(_unavailable) => return Ok(None),
  };
  let path = entry.path();

  classify(&called, path, EntryKind::from(file_type), files)
}

fn classify(
  called: &std::ffi::OsString,
  path: PathBuf,
  kind: EntryKind,
  files: &mut impl FileSystem,
) -> Result<Option<Thing>, Never> {
  match kind {
    EntryKind::Directory => {
      let Ok(name) = visible_name(called);

      return Ok(Some(Thing {
        name,
        path,
        folder: true,
      }));
    }
    EntryKind::File | EntryKind::Link => media_file(called, path, kind, files),
    EntryKind::Other => Ok(None),
  }
}

fn media_file(
  called: &std::ffi::OsString,
  path: PathBuf,
  kind: EntryKind,
  files: &mut impl FileSystem,
) -> Result<Option<Thing>, Never> {
  let Ok(playable) = playable(&path);

  match playable {
    Playable::Yes => {}
    Playable::No => return Ok(None),
  }

  let source = match kind {
    EntryKind::Link => {
      let Ok(target) = link_target(&path, files);
      target
    }
    other @ (EntryKind::Directory | EntryKind::File | EntryKind::Other) => other,
  };

  about_with_path(called, path, source)
}

fn link_target(path: &std::path::Path, files: &mut impl FileSystem) -> Result<EntryKind, Never> {
  Ok(match filesystem::metadata(path).run(files) {
    Ok(target) => EntryKind::from(target.file_type()),
    Err(_missing_target) => EntryKind::Other,
  })
}

fn about_with_path(
  called: &std::ffi::OsString,
  path: PathBuf,
  source: EntryKind,
) -> Result<Option<Thing>, Never> {
  match source {
    EntryKind::File => {
      let Ok(name) = visible_name(called);
      let Ok(title) = console_core_file_names::title(&name);

      Ok(Some(Thing {
        name: title,
        path,
        folder: false,
      }))
    }
    EntryKind::Directory | EntryKind::Link | EntryKind::Other => Ok(None),
  }
}

enum EntryKind {
  Directory,
  File,
  Link,
  Other,
}

impl From<std::fs::FileType> for EntryKind {
  fn from(kind: std::fs::FileType) -> Self {
    match (kind.is_dir(), kind.is_file(), kind.is_symlink()) {
      (true, _, _) => Self::Directory,
      (false, true, _) => Self::File,
      (false, false, true) => Self::Link,
      (false, false, false) => Self::Other,
    }
  }
}

pub(crate) fn visible_name(name: &OsStr) -> Result<String, Never> {
  match name.to_str() {
    Some(text) => Ok(text.to_owned()),
    None => console_operating_system_file_uniform_resource_locators::escaped(Path::new(name)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  AFolder,
  ASong,
}

impl From<bool> for Kind {
  fn from(folder: bool) -> Self {
    match folder {
      true => Self::AFolder,
      false => Self::ASong,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn music_follows_track_links_and_leaves_directory_links_alone()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = prepare_root()?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(root.join("albums")),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link("track.flac", root.join("copy.flac")),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link(
        "missing.flac",
        root.join("broken.flac"),
      ),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link("albums", root.join("other.flac")),
    )?;

    let Ok(listed) = console_operating_system_atomic_writes::LocalFiles::run(things(&root));
    let paths: Vec<_> = listed
      .iter()
      .flat_map(|item| item.path.file_name())
      .collect();

    assert_eq!(paths, ["albums", "copy.flac", "track.flac"]);

    Ok(())
  }

  #[cfg(test)]
  fn prepare_root() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("music-library-entry-types"),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
      &root.join("track.flac"),
      &[],
    ))?;
    Ok(root)
  }

  #[test]
  fn only_what_the_player_plays_is_listed() {
    assert_eq!(playable(Path::new("/a/b.OPUS")), Ok(Playable::Yes));
    assert_eq!(playable(Path::new("/a/b.mp3")), Ok(Playable::Yes));
    assert_eq!(playable(Path::new("/a/cover.jpg")), Ok(Playable::No));
    assert_eq!(playable(Path::new("/a/notes")), Ok(Playable::No));
  }
}
