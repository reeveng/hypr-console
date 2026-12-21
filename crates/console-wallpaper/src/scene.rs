//! Executable Wayland wallpapers registered in a user's Console configuration.
//!
//! The daemon refreshes $XDG_RUNTIME_DIR/console/wallpaper-weather after each
//! successful observation. Scenes can use the word and its modification time
//! to follow the weather without a network request or a restart.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::Effect;
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_never::Never;
use console_core_places::{Base, Locations, application_runtime};
use console_weather_client::conditions::Weather;

use crate::choose::Wanted;
use crate::place::{FileStatus, Name, WallpaperFiles};

pub(crate) const DIRECTORY: &str = "wallpaper-scenes";

#[must_use = "this effect does nothing until it is run"]
pub fn publish_weather<Dependency: WallpaperFiles>(
  weather: Weather,
) -> impl Effect<(), console_core_atomic_writes::Unwritten, Dependency> {
  move |wallpapers: &mut Dependency| {
    let Ok(runtime) = application_runtime().run(wallpapers.places());
    let path = match runtime {
      Some(directory) => directory.join("wallpaper-weather"),
      None => return Ok(()),
    };
    let Ok(word) = weather.word();

    console_core_atomic_writes::whole_with_folders(&path, word.as_bytes()).run(wallpapers.files())
  }
}

fn directory(places: &mut impl Locations) -> Result<Option<PathBuf>, Never> {
  let Ok(config) = Base::Configuration.ours().run(places);

  Ok(config.map(|at| at.join(DIRECTORY)))
}

enum Execution {
  Executable,
  Unavailable,
}

fn executable(path: &Path, files: &mut impl FileSystem) -> Result<Execution, Never> {
  Ok(match filesystem::metadata(path).run(files) {
    Ok(metadata) => {
      match (
        FileStatus::from(metadata.is_file()),
        metadata.permissions().mode() & 0o111,
      ) {
        (FileStatus::File, 1..) => Execution::Executable,
        (FileStatus::File, 0) | (FileStatus::Other, _) => Execution::Unavailable,
      }
    }
    Err(_unavailable) => Execution::Unavailable,
  })
}

#[must_use = "run this effect to resolve the selected scene"]
pub fn selected<Dependency: WallpaperFiles>(
  wanted: &Wanted,
) -> impl Effect<Option<PathBuf>, Never, Dependency> {
  move |wallpapers: &mut Dependency| selected_scene(wanted, wallpapers)
}

fn selected_scene(
  wanted: &Wanted,
  wallpapers: &mut impl WallpaperFiles,
) -> Result<Option<PathBuf>, Never> {
  let Ok(selection) = wanted.scene();
  let Ok(folder) = directory(wallpapers.places());

  let (name, at) = match (selection, folder) {
    (Some(name), Some(at)) => (name, at),
    (None, _) | (Some(_), None) => return Ok(None),
  };
  let checked = match Name::new(name) {
    Ok(checked) => checked,
    Err(_invalid_name) => return Ok(None),
  };
  let path = at.join(checked);
  let Ok(execution) = executable(&path, wallpapers.files());

  Ok(match execution {
    Execution::Executable => Some(path),
    Execution::Unavailable => None,
  })
}

#[must_use = "run this effect to list the installed scenes"]
pub fn every<Dependency: WallpaperFiles>() -> impl Effect<Vec<String>, Never, Dependency> {
  |wallpapers: &mut Dependency| list(wallpapers)
}

fn list(wallpapers: &mut impl WallpaperFiles) -> Result<Vec<String>, Never> {
  let Ok(folder) = directory(wallpapers.places());
  let at = match folder {
    Some(at) => at,
    None => return Ok(Vec::new()),
  };
  let files = wallpapers.files();
  let entries = match filesystem::read_directory(&at).run(files) {
    Ok(entries) => entries,
    Err(fault) => {
      match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          console_core_logging::warn!("{}: {fault}", at.display());
        }
      }

      return Ok(Vec::new());
    }
  };

  let mut names = Vec::new();

  for received in entries {
    let entry = match received {
      Ok(entry) => entry,
      Err(fault) => {
        console_core_logging::warn!("{}: {fault}", at.display());

        continue;
      }
    };
    let name = match entry.file_name().into_string() {
      Ok(name) => name,
      Err(_not_utf8) => continue,
    };
    let _checked = match Name::new(&name) {
      Ok(checked) => checked,
      Err(_invalid_name) => continue,
    };
    let Ok(execution) = executable(&entry.path(), files);

    match execution {
      Execution::Executable => names.push(name),
      Execution::Unavailable => {}
    }
  }

  names.sort();

  Ok(names)
}
