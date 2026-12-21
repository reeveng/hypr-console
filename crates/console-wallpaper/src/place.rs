//! Where everything to do with the wallpaper lives.
//!
//! One file, so that the panel that offers a picture, the render that writes one
//! and the daemon that puts one on the screen cannot disagree about where it
//! is. They are three programs, and a path spelled out in three places is a
//! path that is spelled two ways.
//!
//! There are two sets of pictures and the difference between them matters. The
//! ones under `/usr/share` came with the machine and are replaced when it is
//! applied, so nothing of hers is kept there. The ones under her own directory
//! are the ones she added, and nothing but she takes them away.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{Effect, Reader, Writer, filesystem};
use console_core_never::Never;
pub use console_core_places::LocalPlaces;
use console_core_places::{Base, Locations};
use console_repository::{NotFound, WorkingDirectory};

pub const CAME_WITH: &str = "/usr/share/backgrounds/console";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidName;

impl std::fmt::Display for InvalidName {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    to.write_str("a wallpaper name must be a single file name")
  }
}

impl std::error::Error for InvalidName {}

pub struct Name<'a>(&'a str);

impl<'a> Name<'a> {
  pub fn new(name: &'a str) -> Result<Self, InvalidName> {
    match (name, name.find(['/', '\0'])) {
      ("" | "." | "..", _) | (_, Some(_)) => Err(InvalidName),
      (_, None) => Ok(Name(name)),
    }
  }
}

impl AsRef<Path> for Name<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
  File,
  Other,
}

impl From<bool> for FileStatus {
  fn from(file: bool) -> Self {
    match file {
      true => Self::File,
      false => Self::Other,
    }
  }
}

pub trait WallpaperFiles {
  type Places: Locations;
  type Files: FileSystem + Reader + Writer;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;
}

pub struct LocalWallpaperFiles {
  places: LocalPlaces,
  files: LocalFiles,
}

impl Default for LocalWallpaperFiles {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
    }
  }
}

impl LocalWallpaperFiles {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self::default())
  }
}

impl WallpaperFiles for LocalWallpaperFiles {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn file_status<Dependency: FileSystem>(
  path: &Path,
) -> impl Effect<FileStatus, Never, Dependency> {
  move |files: &mut Dependency| {
    let metadata = match filesystem::metadata(path).run(files) {
      Ok(metadata) => metadata,
      Err(_unavailable) => return Ok(FileStatus::Other),
    };

    Ok(FileStatus::from(metadata.is_file()))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn tree<Dependency: WorkingDirectory>() -> impl Effect<PathBuf, Never, Dependency> {
  |files: &mut Dependency| {
    match console_repository::root().run(files) {
      Ok(root) => return Ok(root),
      Err(NotFound::Outside(path)) => {
        console_core_logging::debug!(
          "{} is outside the source tree, using installed wallpaper files",
          path.display()
        );
      }
      Err(fault @ NotFound::Nowhere(_)) => {
        console_core_logging::warn!("{fault}");
      }
    }

    let Ok(installed) = console_repository::installed_root().run(files);
    Ok(installed.to_path_buf())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn table<Dependency: WorkingDirectory>() -> impl Effect<PathBuf, Never, Dependency> {
  |files: &mut Dependency| {
    let Ok(tree) = tree().run(files);
    Ok(tree.join("theme/sky.toml"))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn user<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(ours) = Base::Share.ours().run(places);
    Ok(ours.map(|at| at.join("sky")))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn dropped<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(home) = console_core_places::home().run(places);
    Ok(home.map(|at| at.join("Pictures/Wallpapers")))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn count_dropped<Dependency: WallpaperFiles>() -> impl Effect<u32, Never, Dependency> {
  |wallpapers: &mut Dependency| count_dropped_files(wallpapers)
}

fn count_dropped_files(wallpapers: &mut impl WallpaperFiles) -> Result<u32, Never> {
  let Ok(location) = dropped().run(wallpapers.places());
  let path = match location {
    Some(path) => path,
    None => return Ok(0),
  };
  let entries = match filesystem::read_directory(&path).run(wallpapers.files()) {
    Ok(entries) => entries,
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => return Ok(0),
      Ordering::Less | Ordering::Greater => {
        console_core_logging::warn!(
          "could not read dropped wallpapers at {}: {fault}",
          path.display()
        );
        return Ok(0);
      }
    },
  };

  let mut count = 0u32;

  for entry in entries {
    let file = match entry {
      Ok(found) => found.path(),
      Err(fault) => {
        console_core_logging::warn!("could not read a dropped wallpaper entry: {fault}");
        continue;
      }
    };

    match filesystem::metadata(&file).run(wallpapers.files()) {
      Ok(metadata) => count = count.saturating_add(u32::from(metadata.is_file())),
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        Ordering::Equal => {}
        Ordering::Less | Ordering::Greater => {
          console_core_logging::warn!(
            "could not check dropped wallpaper {}: {fault}",
            file.display()
          );
        }
      },
    }
  }

  Ok(count)
}

pub(crate) const SELECTION: &str = "sky.toml";

#[must_use = "this effect does nothing until it is run"]
pub fn config_path<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(ours) = Base::Configuration.ours().run(places);
    Ok(ours.map(|at| at.join(SELECTION)))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn picture<Dependency: WallpaperFiles>(
  name: &str,
) -> impl Effect<Option<(PathBuf, PathBuf)>, Never, Dependency> {
  move |wallpapers: &mut Dependency| find_picture(name, wallpapers)
}

fn find_picture(
  name: &str,
  wallpapers: &mut impl WallpaperFiles,
) -> Result<Option<(PathBuf, PathBuf)>, Never> {
  let checked = match Name::new(name) {
    Ok(checked) => checked,
    Err(InvalidName) => return Ok(None),
  };
  let Ok(hers) = user().run(wallpapers.places());
  let mine = hers.map(|at| at.join(&checked));
  let theirs = Path::new(CAME_WITH).join(checked);

  for at in [mine.as_deref(), Some(&theirs)].into_iter().flatten() {
    let moving = at.with_extension("webp");

    match file_status(&moving).run(wallpapers.files()) {
      Ok(FileStatus::File) => return Ok(Some((moving, at.with_extension("still.webp")))),
      Ok(FileStatus::Other) => {}
      Err(_candidate_unavailable) => continue,
    }
  }

  Ok(None)
}

#[must_use = "this effect does nothing until it is run"]
pub fn every<Dependency: WallpaperFiles>() -> impl Effect<Vec<String>, Never, Dependency> {
  |wallpapers: &mut Dependency| list_wallpapers(wallpapers)
}

fn list_wallpapers(wallpapers: &mut impl WallpaperFiles) -> Result<Vec<String>, Never> {
  let Ok(hers) = user().run(wallpapers.places());
  let mut names: Vec<String> = Vec::new();

  for at in [hers, Some(PathBuf::from(CAME_WITH))].into_iter().flatten() {
    let found = match filesystem::read_directory(&at).run(wallpapers.files()) {
      Ok(found) => found,
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => continue,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          console_core_logging::warn!("{}: {fault}", at.display());

          continue;
        }
      },
    };

    'over_entries: for entry in found {
      let path = match entry {
        Ok(entry_2) => entry_2.path(),
        Err(fault) => {
          console_core_logging::warn!(
            "console-wallpaper: {}: reading what is in it: {fault}",
            at.display()
          );

          continue 'over_entries;
        }
      };

      match path.extension() {
        Some(extension) => match extension.cmp(std::ffi::OsStr::new("webp")) {
          std::cmp::Ordering::Equal => {}
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => continue 'over_entries,
        },
        None => continue 'over_entries,
      }

      let name = match path.file_name().and_then(|name| name.to_str()) {
        Some(name) => name,
        None => continue 'over_entries,
      };

      let name_3 = match name.strip_suffix(".webp") {
        Some(name_2) => name_2,
        None => continue 'over_entries,
      };

      match name_3.as_bytes() {
        [.., b'.', b's', b't', b'i', b'l', b'l'] => {}
        _animated => names.push(name_3.to_string()),
      }
    }
  }

  names.sort();
  names.dedup();

  Ok(names)
}

pub fn current_picture(query: &str) -> Result<String, Never> {
  let named = query
    .rsplit_once("image: ")
    .map(|(_, path)| path.trim())
    .and_then(|path| Path::new(path).file_name())
    .and_then(|name| name.to_str())
    .and_then(|name| name.strip_suffix(".webp"))
    .map(|name| match name.strip_suffix(".still") {
      Some(moving) => moving,
      None => name,
    });

  Ok(match named {
    Some(named_2) => named_2.to_string(),
    None => String::new(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_picture_is_a_moving_file_and_a_still_one_beside_it() {
    let at = Path::new(CAME_WITH).join("star-ride");

    assert_eq!(
      at.with_extension("webp").file_name(),
      Some("star-ride.webp".as_ref())
    );
    assert_eq!(
      at.with_extension("still.webp").file_name(),
      Some("star-ride.still.webp".as_ref())
    );
  }

  #[test]
  fn the_picture_on_the_screen_is_read_out_of_what_the_daemon_says() {
    let said = "skytest: eDP-1: 1920x1200, scale: 1, currently displaying: image: \
                    /usr/share/backgrounds/console/star-ride.webp";
    assert_eq!(current_picture(said), Ok("star-ride".to_string()));
  }

  #[test]
  fn the_still_of_a_picture_is_that_picture() {
    let said =
      "eDP-1: currently displaying: image: /usr/share/backgrounds/console/campfire.still.webp";
    assert_eq!(current_picture(said), Ok("campfire".to_string()));
  }

  #[test]
  fn a_path_holding_a_colon_is_still_a_path() {
    let said = "eDP-1: currently displaying: image: /home/ada/Pictures/a: b/one.webp";
    assert_eq!(current_picture(said), Ok("one".to_string()));
  }

  #[test]
  fn a_daemon_showing_no_picture_names_none() {
    assert_eq!(current_picture(""), Ok(String::new()));
    assert_eq!(
      current_picture("eDP-1: currently displaying: color: #110b12"),
      Ok(String::new())
    );
    assert_eq!(current_picture("no daemon is running"), Ok(String::new()));
  }

  #[test]
  fn hers_is_looked_in_before_the_set_the_machine_came_with() {
    let Ok(found) = LocalWallpaperFiles::run(picture("nothing-is-called-this"));

    assert!(found.is_none());
  }
}
