//! The library scan can be observed and claimed independently of the window.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{Effect, LocalFiles, Writer, filesystem, open_lock_file};
use console_core_never::Never;
pub use console_device_locations::LocalPlaces;
use console_device_locations::{Base, Locations};
use console_core_state_machine::portable::run_shared;

pub const LOCK_NAME: &str = "analysis.lock";
pub const BUSY_EXIT_CODE: u8 = 2;

pub trait ScanServices {
  type Files: FileSystem + Writer;
  type Places: Locations;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;
}

pub struct LocalScan {
  files: LocalFiles,
  places: LocalPlaces,
}

impl LocalScan {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| {
      Ok(Self {
        files: LocalFiles,
        places: LocalPlaces,
      })
    }
  }
}

impl ScanServices for LocalScan {
  type Files = LocalFiles;
  type Places = LocalPlaces;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }
}

pub enum Claim {
  Started(Guard),
  AlreadyRunning,
}

pub struct Guard(File);

impl Drop for Guard {
  fn drop(&mut self) {
    match run_shared(filesystem::unlock(), &self.0) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("could not release the Music Library scan: {fault}")
      }
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activity {
  Unknown,
  Idle,
  Running,
}

#[must_use = "this effect does nothing until it is run"]
pub fn directory<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(root) = Base::Cache.ours().run(places);
    Ok(root.map(|at| at.join("music")))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn claim<Dependency: ScanServices>() -> impl Effect<Claim, io::Error, Dependency> {
  |services: &mut Dependency| {
    let Ok(directory) = directory().run(services.places());
    let cache =
      directory.ok_or_else(|| io::Error::other("Music Library cache is unavailable"))?;
    let files = services.files();
    filesystem::create_folders(&cache).run(files)?;

    acquire(&cache.join(LOCK_NAME), files)
  }
}

fn acquire(at: &Path, files: &mut impl Writer) -> io::Result<Claim> {
  let file = open_lock_file(at).run(files)?;

  match run_shared(filesystem::try_lock(), &file) {
    Ok(()) => Ok(Claim::Started(Guard(file))),
    Err(std::fs::TryLockError::WouldBlock) => Ok(Claim::AlreadyRunning),
    Err(std::fs::TryLockError::Error(fault)) => Err(fault),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn activity<Dependency: ScanServices>() -> impl Effect<Activity, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(cache) = directory().run(services.places());
    observe_scan(cache.as_deref(), services.files())
  }
}

fn observe_scan(
  directory: Option<&Path>,
  files: &mut impl FileSystem,
) -> Result<Activity, Never> {
  let active = match directory {
    Some(cache) => observed(&cache.join(LOCK_NAME), files),
    None => return Ok(Activity::Unknown),
  };

  Ok(match active {
    Ok(activity) => activity,
    Err(fault) => {
      console_core_logging::warn!("could not check the Music Library scan: {fault}");

      Activity::Unknown
    }
  })
}

fn observed(at: &Path, files: &mut impl FileSystem) -> io::Result<Activity> {
  let file = match filesystem::open_read_only(at).run(files) {
    Ok(file) => file,
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      Ordering::Equal => return Ok(Activity::Idle),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };

  observed_with_file(&file)
}

fn observed_with_file(file: &File) -> io::Result<Activity> {
  match run_shared(filesystem::try_lock_shared(), file) {
    Ok(()) => Ok(Activity::Idle),
    Err(std::fs::TryLockError::WouldBlock) => Ok(Activity::Running),
    Err(std::fs::TryLockError::Error(fault)) => Err(fault),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unavailable_cache_cannot_confirm_that_the_scan_is_idle() {
    assert_eq!(observe_scan(None, &mut LocalFiles), Ok(Activity::Unknown));
  }

  #[test]
  fn a_second_scan_observes_the_first_until_it_finishes() -> io::Result<()> {
    let (at, first) = check_cache()?;
    let guard = match first {
      Claim::Started(guard) => guard,
      Claim::AlreadyRunning => {
        return Err(io::Error::other("the first scan could not claim its lock"));
      }
    };

    let during = observed(&at, &mut LocalFiles)?;
    assert_eq!(during, Activity::Running);
    let overlapping = acquire(&at, &mut LocalFiles)?;
    assert!(matches!(overlapping, Claim::AlreadyRunning));
    drop(guard);

    check_observed(&at)
  }

  #[cfg(test)]
  fn check_cache() -> io::Result<(PathBuf, Claim)> {
    let cache = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("music-library-scan"),
    )
    .map_err(io::Error::other)?;
    let at = cache.join(LOCK_NAME);
    let before = observed(&at, &mut LocalFiles)?;
    assert_eq!(before, Activity::Idle);

    let first = acquire(&at, &mut LocalFiles)?;
    Ok((at, first))
  }

  #[cfg(test)]
  fn check_observed(at: &PathBuf) -> io::Result<()> {
    let after = observed(at, &mut LocalFiles)?;
    assert_eq!(after, Activity::Idle);
    let retry = acquire(at, &mut LocalFiles)?;
    assert!(matches!(retry, Claim::Started(_)));

    Ok(())
  }
}
