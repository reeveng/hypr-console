//! Read a Console installation or its theme settings on Unix hosts.

use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{LocalFiles, Stored, filesystem};
use console_core_color::palette::{ThemeSettings, WearingError};
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces};
use console_device_palette::Installation;

const BIN: &str = "usr/local/bin";
pub const SPENT: &str = "usr/local/lib/console/palette.sh";

pub(super) fn installed(location: Installation) -> Result<Option<String>, WearingError> {
  let at = match location {
    Installation::AlongsideExecutable => {
      let me = LocalInternalPrograms
        .current_executable()
        .map_err(WearingError::Lost)?;
      let Ok(path) = beside(&me);
      path
    }
    Installation::System => Path::new("/").join(SPENT),
  };

  LocalFiles::run(filesystem::read_text(&at))
    .map(Some)
    .map_err(|why| WearingError::Unread { at, why })
}

pub(super) fn configured() -> Result<Option<ThemeSettings>, Never> {
  let at = match settings_path() {
    Ok(Some(at)) => at,
    Ok(None) => return Ok(None),
  };
  let Ok(stored) = LocalFiles::run(console_operating_system_atomic_writes::read(&at));

  match stored {
    Stored::Text(written) => ThemeSettings::read(&written).map(Some),
    Stored::Absent => Ok(None),
    Stored::Failed(fault) => {
      console_core_logging::warn!("reading {}: {fault}", at.display());
      Ok(None)
    }
  }
}

pub(super) fn save(settings: &ThemeSettings) -> io::Result<()> {
  let Ok(configured) = settings_path();
  let at = configured
    .ok_or_else(|| io::Error::other("Console's configuration directory is unavailable"))?;
  let Ok(written) = settings.serialize();

  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    &at,
    written.as_bytes(),
  ))
  .map_err(io::Error::other)
}

fn settings_path() -> Result<Option<PathBuf>, Never> {
  let Ok(at) = LocalPlaces::run(Base::Configuration.ours());
  Ok(at.map(|directory| directory.join("color-theme")))
}

fn beside(program: &Path) -> Result<PathBuf, Never> {
  let mut root = program.parent();

  for _ in Path::new(BIN).components() {
    root = root.and_then(Path::parent);
  }

  Ok(match root {
    Some(root_2) => root_2.join(SPENT),
    None => Path::new("/").join(SPENT),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_program_installed_at_the_root_spends_the_palette_at_the_root() {
    assert_eq!(
      beside(Path::new("/usr/local/bin/console-keyboard")),
      Ok(PathBuf::from("/usr/local/lib/console/palette.sh"))
    );
  }

  #[test]
  fn a_program_installed_in_a_staged_tree_spends_that_trees_palette() {
    assert_eq!(
      beside(Path::new("/s/session-1/usr/local/bin/console-keyboard")),
      Ok(PathBuf::from(
        "/s/session-1/usr/local/lib/console/palette.sh"
      ))
    );
  }

  #[test]
  fn a_program_nowhere_near_a_tree_falls_back_to_the_root() {
    assert_eq!(
      beside(Path::new("console-keyboard")),
      Ok(PathBuf::from("/usr/local/lib/console/palette.sh"))
    );
  }
}
