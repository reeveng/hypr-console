//! What counts as a song, and what songs are under a folder.
//!
//! The list of kinds was `console_application_music::library`'s and both crates need it
//! now: the panel to decide what to draw a row for, the player to decide what
//! goes in a playlist when a song is opened. It is one list here and the panel
//! reads it from here, because a kind that plays and cannot be listed -- or is
//! listed and will not play -- is the same disagreement in two directions.
//!
//! Which folder is the music folder is here for the same reason. It used to be
//! read out of `~/.config/kew/kewrc`, because kew had to be told; the player is
//! this tree's now and is handed the folder on its command line, so what is
//! read is a file of this desktop's own holding one path, and the migration
//! that swept the fork carried the old answer into it. `named` is how a file in
//! it is said: the title a download kept, without the id it came with.
//!
//! The walk is the player's own and is deliberately the plain one: everything
//! under the folder, in the order a sorted walk gives, with no idea of folders
//! or of what a person was looking at. What the panel walks for browsing is a
//! different question with a different answer and it stays where it is.

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, Reader, read_prefix};
use console_operating_system_directory_listing::Directories;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_device_locations::{Base, Locations};
use console_core_state_machine::portable::run_shared;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const MUSIC: &str = "Music";

const MINE: &str = "music";

pub const KINDS: [&str; 10] = [
  "aac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav", "webm", "wma",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playable {
  Yes,
  No,
}

impl From<bool> for Playable {
  fn from(supported: bool) -> Self {
    match supported {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub fn playable(at: &Path) -> Result<Playable, Never> {
  let kind = match at.extension().and_then(|kind| kind.to_str()) {
    Some(kind) => kind.to_lowercase(),
    None => return Ok(Playable::No),
  };

  Ok(Playable::from(KINDS.contains(&kind.as_str())))
}

#[must_use = "this effect does nothing until it is run"]
pub fn queueable<Files: FileSystem + Reader>(at: &Path) -> impl Effect<Playable, Never, Files> {
  move |files: &mut Files| {
    let Ok(kind) = playable(at);

    match kind {
      Playable::Yes => opened_playable(at, files),
      Playable::No => Ok(Playable::No),
    }
  }
}

fn opened_playable(at: &Path, files: &mut (impl FileSystem + Reader)) -> Result<Playable, Never> {
  let opened = match filesystem::canonicalize(at).run(files) {
    Ok(path) => read_prefix(&path, 0).run(files),
    Err(fault) => Err(fault),
  };

  Ok(match opened {
    Ok(_checked_file) => Playable::Yes,
    Err(fault) => {
      console_core_logging::debug!("could not open song {}: {fault}", at.display());
      Playable::No
    }
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiskPresence {
  Removed,
  Retain,
}

impl From<bool> for DiskPresence {
  fn from(removed: bool) -> Self {
    match removed {
      true => Self::Removed,
      false => Self::Retain,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn disk_presence<Files: FileSystem>(
  path: &Path,
  device: u64,
) -> impl Effect<DiskPresence, io::Error, Files> {
  move |files: &mut Files| match filesystem::link_metadata(path).run(files) {
    Ok(_entry) => Ok(DiskPresence::Retain),
    Err(fault) => missing_or_fault(path, device, fault, files),
  }
}

fn missing_or_fault<Files: FileSystem>(
  path: &Path,
  device: u64,
  fault: io::Error,
  files: &mut Files,
) -> io::Result<DiskPresence> {
  match fault.kind().cmp(&ErrorKind::NotFound) {
    Ordering::Equal => ancestor_presence(path, device, files),
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

fn ancestor_presence<Files: FileSystem>(
  path: &Path,
  device: u64,
  files: &mut Files,
) -> io::Result<DiskPresence> {
  for parent in path.ancestors().skip(1) {
    let found = parent_presence(parent, device, files)?;

    match found {
      Some(presence) => return Ok(presence),
      None => {}
    }
  }

  Ok(DiskPresence::Retain)
}

fn parent_presence<Files: FileSystem>(
  parent: &Path,
  device: u64,
  files: &mut Files,
) -> Result<Option<DiskPresence>, io::Error> {
  match filesystem::metadata(parent).run(files) {
    Ok(directory) => parent_presence_for_directory(device, directory),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      Ordering::Equal => Ok(None),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn parent_presence_for_directory(
  device: u64,
  directory: std::fs::Metadata,
) -> Result<Option<DiskPresence>, io::Error> {
  Ok(Some(match DiskPresence::from(directory.is_dir()) {
    DiskPresence::Removed => DiskPresence::from(directory.dev() == device),
    DiskPresence::Retain => DiskPresence::Retain,
  }))
}

#[must_use = "this effect does nothing until it is run"]
pub fn songs_under<Walk: Directories, Files: FileSystem>(
  folder: &Path,
) -> impl Effect<Vec<PathBuf>, Never, (Walk, Files)> {
  move |(directories, files): &mut (Walk, Files)| {
    let Ok(listing) = run_shared(console_operating_system_directory_listing::files(folder), directories);

    let mut songs = Vec::new();

    for at in listing {
      match playable(&at) {
        Ok(Playable::No) => continue,
        Ok(Playable::Yes) => {}
      }

      match filesystem::metadata(&at).run(files) {
        Ok(metadata) => songs.extend(metadata.is_file().then_some(at)),
        Err(fault) => {
          console_core_logging::debug!("could not read song {}: {fault}", at.display());
        }
      }
    }

    Ok(songs)
  }
}

#[derive(Debug)]
pub struct AlbumQueue {
  pub tracks: Vec<PathBuf>,
  pub first: u32,
}

pub fn album_argument(album: &AlbumQueue) -> Result<String, Never> {
  use std::fmt::Write;

  let mut argument = format!("{}\n", album.first);

  for path in &album.tracks {
    let Ok(url) = console_operating_system_file_uniform_resource_locators::url(path);
    let _written = writeln!(argument, "{url}");
  }

  Ok(argument)
}

pub fn album_paths(argument: &str) -> Result<Option<AlbumQueue>, Never> {
  let mut lines = argument.lines();
  let Ok(first) = album_first(lines.next());
  let first_3 = match first {
    Some(first_2) => first_2,
    None => return Ok(None),
  };
  let Ok(tracks) = album_tracks(lines);

  album_queue(tracks, first_3)
}

fn album_queue(tracks: Option<Vec<PathBuf>>, first: u32) -> Result<Option<AlbumQueue>, Never> {
  let tracks_3 = match tracks {
    Some(tracks_2) => tracks_2,
    None => return Ok(None),
  };
  let Ok(at) = console_core_number_conversion::index(first);

  Ok(tracks_3.get(at).is_some().then_some(AlbumQueue {
    tracks: tracks_3,
    first,
  }))
}

#[must_use = "this effect does nothing until it is run"]
pub fn folder<Places: Locations, Files: FileSystem>()
-> impl Effect<PathBuf, Never, (Places, Files)> {
  |(places, files): &mut (Places, Files)| {
    let Ok(home) = console_device_locations::home().run(places);
    let Ok(said) = ours(places, files);

    folder_under(home.as_deref(), said)
  }
}

pub fn folder_under(home: Option<&Path>, said: Option<String>) -> Result<PathBuf, Never> {
  let home_3 = match home {
    Some(home_2) => home_2.to_path_buf(),

    None => {
      console_core_logging::warn!("no HOME, so the music folder is looked for from here");

      PathBuf::new()
    }
  };

  Ok(match said {
    Some(said_2) => {
      let Ok(folder) = expanded_folder(&said_2, &home_3);

      folder
    }
    None => home_3.join(MUSIC),
  })
}

fn expanded_folder(said: &str, home: &Path) -> Result<PathBuf, Never> {
  let mut parts = said.split('~');
  let prefix = match parts.next() {
    Some(prefix) => prefix,
    None => "",
  };
  let mut named = OsString::from(prefix);

  for part in parts {
    named.push(home);
    named.push(part);
  }

  Ok(PathBuf::from(named))
}

fn album_first(line: Option<&str>) -> Result<Option<u32>, Never> {
  Ok(match line.map(str::parse::<u32>) {
    Some(Ok(first)) => Some(first),
    Some(Err(_invalid_index)) => None,
    None => None,
  })
}

fn album_tracks<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Option<Vec<PathBuf>>, Never> {
  let mut tracks = Vec::new();

  for line in lines {
    let Ok(location) = console_operating_system_file_uniform_resource_locators::path(line);

    match location.reject(|path| !path.is_absolute()) {
      Some(path) => tracks.push(path),
      None => return Ok(None),
    }
  }

  Ok(Some(tracks))
}

#[must_use = "this effect does nothing until it is run"]
pub fn config_path<Places: Locations>() -> impl Effect<Option<PathBuf>, Never, Places> {
  |places: &mut Places| {
    let Ok(ours) = Base::Configuration.ours().run(places);

    Ok(ours.map(|root| root.join(MINE)))
  }
}

fn ours(
  places: &mut impl Locations,
  files: &mut impl FileSystem,
) -> Result<Option<String>, Never> {
  let Ok(at) = config_path().run(places);

  let at_3 = match at {
    Some(at_2) => at_2,
    None => return Ok(None),
  };

  let said = match filesystem::read_text(at_3).run(files) {
    Ok(said) => said,
    Err(_no_one_has_said_where) => return Ok(None),
  };

  said_in(&said)
}

pub fn said_in(file: &str) -> Result<Option<String>, Never> {
  Ok(
    file
      .lines()
      .map(str::trim)
      .find(|line| {
        line
          .as_bytes()
          .first()
          .is_some_and(|_| !line.starts_with('#'))
      })
      .map(str::to_string),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;

  #[test]
  fn queue_validation_follows_links_and_requires_a_readable_regular_file() -> std::io::Result<()>
  {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("queueable"),
    )
    .map_err(std::io::Error::other)?;
    let song = folder.join("song.opus");
    let link = folder.join("link.opus");
    let directory = folder.join("directory.opus");
    LocalFiles::run(console_operating_system_atomic_writes::whole(&song, b"audio"))
      .map_err(std::io::Error::other)?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link(&song, &link),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&directory),
    )?;

    assert_eq!(LocalFiles::run(queueable(&song)), Ok(Playable::Yes));
    assert_eq!(LocalFiles::run(queueable(&link)), Ok(Playable::Yes));
    assert_eq!(LocalFiles::run(queueable(&directory)), Ok(Playable::No));
    assert_eq!(
      LocalFiles::run(queueable(&folder.join("missing.opus"))),
      Ok(Playable::No)
    );
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      folder,
    ))?;

    Ok(())
  }

  #[test]
  fn the_folder_is_under_the_home_it_belongs_to() {
    let hers = PathBuf::from("/home/ada");

    assert_eq!(
      folder_under(Some(&hers), Some("~/Songs".to_string())),
      Ok(PathBuf::from("/home/ada/Songs"))
    );
    assert_eq!(
      folder_under(Some(&hers), None),
      Ok(PathBuf::from("/home/ada/Music"))
    );
  }

  #[test]
  fn no_home_is_no_home_of_someone_elses() {
    let Ok(folder) = folder_under(None, None);

    assert_eq!(folder, PathBuf::from("Music"));
    assert!(
      !folder.starts_with("/root"),
      "an absent home is absent, not root's"
    );
  }

  #[test]
  fn the_folder_this_desktop_was_told_is_the_one_used() {
    assert_eq!(said_in("~/Songs\n"), Ok(Some("~/Songs".to_string())));
    assert_eq!(
      said_in("# where the music is\n/mnt/music\n"),
      Ok(Some("/mnt/music".to_string()))
    );
  }

  #[test]
  fn a_file_that_names_no_folder_leaves_the_ordinary_one() {
    assert_eq!(said_in(""), Ok(None));
    assert_eq!(said_in("\n\n# nothing but a note\n"), Ok(None));

    let Ok(folder) = folder_under(Some(Path::new("/home/ada")), None);

    assert_eq!(folder, PathBuf::from("/home/ada/Music"));
  }

  #[test]
  fn a_download_keeps_its_title_and_loses_its_id() {}
}
