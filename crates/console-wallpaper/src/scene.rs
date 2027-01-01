//! Executable Wayland wallpapers registered in a user's Console configuration.
//!
//! The daemon refreshes $XDG_RUNTIME_DIR/console/wallpaper-weather after each
//! successful observation. Scenes can use the word and its modification time
//! to follow the weather without a network request or a restart.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::Effect;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_core_never::Never;
use console_device_locations::{Base, Locations, application_runtime};
use console_weather_client::conditions::Weather;

use crate::choose::Wanted;
use crate::place::{FileStatus, Name, WallpaperFiles};

pub(crate) const DIRECTORY: &str = "wallpaper-scenes";

/// Each feed is a single, atomically replaced word. Weather keeps its own
/// freshness clock even when the light or the selected scene changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, console_core_words::Words)]
pub enum Feed {
  #[words(file = "wallpaper-weather", variable = "CONSOLE_WALLPAPER_WEATHER")]
  Weather,
  #[words(file = "wallpaper-sky", variable = "CONSOLE_WALLPAPER_SKY")]
  Sky,
  #[words(file = "wallpaper-season", variable = "CONSOLE_WALLPAPER_SEASON")]
  Season,
  #[words(file = "wallpaper-moon", variable = "CONSOLE_WALLPAPER_MOON")]
  Moon,
}

impl Feed {
  pub const ALL: [Self; 4] = [Self::Weather, Self::Sky, Self::Season, Self::Moon];

  pub fn path(self, runtime: &Path) -> Result<PathBuf, Never> {
    let Ok(file) = self.file();
    Ok(runtime.join(file))
  }

  fn publish(
    self,
    word: &str,
    wallpapers: &mut impl WallpaperFiles,
  ) -> Result<(), console_operating_system_atomic_writes::Unwritten> {
    let Ok(runtime) = application_runtime().run(wallpapers.places());
    let directory = match runtime {
      Some(directory) => directory,
      None => return Ok(()),
    };
    let Ok(path) = self.path(&directory);
    console_operating_system_atomic_writes::whole_with_folders(&path, word.as_bytes()).run(wallpapers.files())
  }
}

#[must_use = "publish only a successful weather reading"]
pub fn publish_weather<Dependency: WallpaperFiles>(
  weather: Weather,
) -> impl Effect<(), console_operating_system_atomic_writes::Unwritten, Dependency> {
  move |wallpapers: &mut Dependency| {
    let Ok(word) = weather.word();
    Feed::Weather.publish(word, wallpapers)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Light {
  pub sky: crate::sun::Sky,
  pub season: crate::sun::Season,
  pub moon: crate::moon::Moon,
}

impl From<crate::choose::Outside> for Light {
  fn from(outside: crate::choose::Outside) -> Self {
    Self {
      sky: outside.sky,
      season: outside.season,
      moon: outside.moon,
    }
  }
}

impl Light {
  #[must_use = "publish the local sky without disclosing coordinates"]
  pub fn publish<Dependency: WallpaperFiles>(
    self,
  ) -> impl Effect<(), console_operating_system_atomic_writes::Unwritten, Dependency> {
    move |wallpapers: &mut Dependency| {
      let Ok(sky) = self.sky.word();
      let Ok(season) = self.season.word();
      let Ok(moon) = self.moon.word();
      Feed::Sky.publish(sky, wallpapers)?;
      Feed::Season.publish(season, wallpapers)?;
      Feed::Moon.publish(moon, wallpapers)
    }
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

fn runnable(
  name: &str,
  at: &Path,
  wallpapers: &mut impl WallpaperFiles,
) -> Result<Option<PathBuf>, Never> {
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

  runnable(name, &at, wallpapers)
}

#[must_use = "run this effect to list the installed scenes"]
pub fn every<Dependency: WallpaperFiles>() -> impl Effect<Vec<String>, Never, Dependency> {
  |wallpapers: &mut Dependency| list(wallpapers)
}

fn missing_directory(at: &Path, fault: std::io::Error) -> Result<(), Never> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("{}: {fault}", at.display());
    }
  }

  Ok(())
}

fn opened(at: &Path, files: &mut impl FileSystem) -> Result<Option<filesystem::ReadDir>, Never> {
  match filesystem::read_directory(at).run(files) {
    Ok(entries) => Ok(Some(entries)),
    Err(fault) => {
      let Ok(()) = missing_directory(at, fault);

      Ok(None)
    }
  }
}

fn keep_executable(
  name: String,
  path: &Path,
  files: &mut impl FileSystem,
) -> Result<Option<String>, Never> {
  let _checked = match Name::new(&name) {
    Ok(checked) => checked,
    Err(_invalid_name) => return Ok(None),
  };
  let Ok(execution) = executable(path, files);

  Ok(match execution {
    Execution::Executable => Some(name),
    Execution::Unavailable => None,
  })
}

fn accepted(
  at: &Path,
  received: std::io::Result<filesystem::DirectoryEntry>,
  files: &mut impl FileSystem,
) -> Result<Option<String>, Never> {
  let entry = match received {
    Ok(entry) => entry,
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", at.display());

      return Ok(None);
    }
  };
  let name = match entry.file_name().into_string() {
    Ok(name) => name,
    Err(_not_utf8) => return Ok(None),
  };

  keep_executable(name, &entry.path(), files)
}

fn named(
  at: &Path,
  entries: filesystem::ReadDir,
  files: &mut impl FileSystem,
) -> Result<Vec<String>, Never> {
  let mut names = Vec::new();

  for received in entries {
    let Ok(name) = accepted(at, received, files);

    match name {
      Some(name_2) => names.push(name_2),
      None => {}
    }
  }

  Ok(names)
}

fn list(wallpapers: &mut impl WallpaperFiles) -> Result<Vec<String>, Never> {
  let Ok(folder) = directory(wallpapers.places());
  let at = match folder {
    Some(at) => at,
    None => return Ok(Vec::new()),
  };
  let Ok(opened) = opened(&at, wallpapers.files());
  let entries = match opened {
    Some(entries) => entries,
    None => return Ok(Vec::new()),
  };
  let Ok(mut names) = named(&at, entries, wallpapers.files());

  names.sort();

  Ok(names)
}
