//! What is in the music folder, as the panel browses it.
//!
//! Which folder that is, and what counts as a song, are not decided here. The
//! player owns both, because a kind that plays and cannot be listed -- or is
//! listed and will not play -- is one disagreement wearing two faces, and a
//! download saving a song asks the same folder without drawing a panel.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use console_core_never::Never;

pub use console_music_service::library::{
  KINDS, Playable, config_path, folder, folder_under, playable, said_in,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thing {
  pub name: String,
  pub path: PathBuf,
  pub folder: bool,
}

pub fn things(folder: &Path) -> Result<Vec<Thing>, Never> {
  let reading = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(folder),
  ) {
    Ok(reading) => reading,
    Err(_unreadable) => return Ok(Vec::new()),
  };

  let mut things: Vec<Thing> = Vec::new();

  for entry in reading.flatten() {
    let about = about(&entry)?;

    match about {
      Some(thing) => things.push(thing),
      None => {}
    }
  }

  things.sort_by_cached_key(|thing| (!thing.folder, thing.name.to_lowercase()));

  Ok(things)
}

fn about(
  entry: &console_core_atomic_writes::filesystem::DirectoryEntry,
) -> Result<Option<Thing>, Never> {
  let called = entry.file_name();

  match bool::then_some(called.as_encoded_bytes().starts_with(b"."), ()) {
    ::core::option::Option::Some(()) => return Ok(None),
    ::core::option::Option::None => {}
  }

  let kind = match entry.file_type() {
    Ok(kind) => kind,
    Err(_unavailable) => return Ok(None),
  };
  let path = entry.path();

  match kind.is_dir().then_some(()) {
    Some(()) => {
      let Ok(name) = visible_name(&called);

      return Ok(Some(Thing {
        name,
        path,
        folder: true,
      }));
    }
    None => {}
  }

  let Ok(playable) = playable(&path);

  match playable {
    Playable::Yes => {}
    Playable::No => return Ok(None),
  }

  let is_file = match kind.is_symlink().then_some(()) {
    Some(()) => match path.metadata() {
      Ok(target) => target.is_file(),
      Err(_missing_target) => return Ok(None),
    },
    None => kind.is_file(),
  };

  match is_file.then_some(()) {
    Some(()) => {
      let Ok(name) = visible_name(&called);
      let Ok(title) = console_core_file_names::title(&name);

      Ok(Some(Thing {
        name: title,
        path,
        folder: false,
      }))
    }
    None => Ok(None),
  }
}

pub(crate) fn visible_name(name: &OsStr) -> Result<String, Never> {
  match name.to_str() {
    Some(text) => Ok(text.to_owned()),
    None => console_core_file_uniform_resource_locators::escaped(Path::new(name)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  AFolder,
  ASong,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn music_follows_track_links_and_leaves_directory_links_alone()
  -> Result<(), Box<dyn std::error::Error>> {
    use std::fs::create_dir;
    use std::os::unix::fs::symlink;

    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("music-library-entry-types"),
    )?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole_with_folders(
      &root.join("track.flac"),
      &[],
    ))?;
    create_dir(root.join("albums"))?;
    symlink("track.flac", root.join("copy.flac"))?;
    symlink("missing.flac", root.join("broken.flac"))?;
    symlink("albums", root.join("other.flac"))?;

    let Ok(listed) = things(&root);
    let paths: Vec<_> = listed
      .iter()
      .filter_map(|item| item.path.file_name())
      .collect();

    assert_eq!(paths, ["albums", "copy.flac", "track.flac"]);

    Ok(())
  }

  #[test]
  fn only_what_the_player_plays_is_listed() {
    assert_eq!(playable(Path::new("/a/b.OPUS")), Ok(Playable::Yes));
    assert_eq!(playable(Path::new("/a/b.mp3")), Ok(Playable::Yes));
    assert_eq!(playable(Path::new("/a/cover.jpg")), Ok(Playable::No));
    assert_eq!(playable(Path::new("/a/notes")), Ok(Playable::No));
  }
}
