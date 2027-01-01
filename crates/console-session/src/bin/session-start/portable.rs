//! An import waits beside the automatic checkpoint until the login lock
//! is held. A failed merge leaves it available for an idempotent retry.

use console_core_atomic_writes::{LocalFiles, filesystem, whole_in_new_file_with_folders};
use console_core_never::Never;
use console_core_places::{Base, LocalPlaces};
use console_defaults::LocalDefaults;
use console_resume::session::configuration::{self, Backend};
use std::path::{Path, PathBuf};

type Failure = Box<dyn std::error::Error>;
const PENDING: &str = "pending-os.json";

fn session() -> Result<PathBuf, Failure> {
  let Ok(root) = LocalPlaces::run(configuration::directory());
  let base = root.ok_or("no session directory")?;

  Ok(base.join(configuration::DEFAULT))
}

fn copy_checked(source: &Path, destination: &Path) -> Result<(), Failure> {
  let saved = LocalFiles::run(configuration::load(source))?;
  let document = saved.ok_or("missing OS configuration")?;
  let text = document.encoded()?;
  LocalFiles::run(whole_in_new_file_with_folders(destination, text.as_bytes()))?;
  Ok(())
}

pub(super) fn stage(source: &Path) -> Result<(), Failure> {
  let at = session()?;
  copy_checked(source, &at.join(PENDING))
}

pub(super) fn export(destination: &Path) -> Result<(), Failure> {
  let at = session()?;
  copy_checked(&at.join(configuration::FILE), destination)
}

fn apply_pending(at: &Path, folder: &Path) -> Result<(), Failure> {
  let pending = at.join(PENDING);
  let staged = LocalFiles::run(configuration::load(&pending))?;

  match staged {
    None => Ok(()),
    Some(document) => {
      let merged = LocalFiles::run(document.with_local_displays(at))?;
      let text = merged.encoded()?;
      let settings = merged.assignments()?;
      LocalDefaults::run(console_defaults::merge(folder, &settings))?;
      LocalFiles::run(console_core_atomic_writes::whole(
        &at.join(configuration::FILE),
        text.as_bytes(),
      ))?;
      LocalFiles::run(filesystem::remove_file(pending))?;
      Ok(())
    }
  }
}

fn restore() -> Result<Option<Backend>, Failure> {
  let at = session()?;
  let Ok(directory) = LocalPlaces::run(Base::Configuration.ours());

  match directory {
    Some(folder) => match apply_pending(&at, &folder) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("session-start: OS import remains pending: {fault}")
      }
    },
    None => console_core_logging::warn!("session-start: missing preferences directory"),
  }
  let saved = LocalFiles::run(configuration::load(&at.join(configuration::FILE)))?;
  Ok(saved.map(|document| document.compositor))
}

pub(super) fn remembered() -> Result<Option<Backend>, Never> {
  Ok(match restore() {
    Ok(saved) => saved,
    Err(fault) => {
      console_core_logging::warn!("session-start: reading OS configuration: {fault}");
      None
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::{run_shared, whole};
  use console_core_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn staging_refuses_overwrites_and_retries_a_busy_destination() -> Result<(), Failure> {
    let root = LocalTemporaryDirectories::run(private("os-import"))?;
    let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing test directory: {fault}")
    });
    let folder = at.join("settings");
    let source = at.join("transfer.json");
    let pending = at.join(PENDING);
    let active = at.join(configuration::FILE);
    let defaults = folder.join(console_defaults::NAMED);
    let Ok(profile) = console_defaults::Profile::from_text("clock=12\n");
    let imported = configuration::Configuration::from_defaults(Backend::Console, &profile)?;
    let text = imported.encoded()?;
    LocalFiles::run(whole(&source, b"{}"))?;
    assert!(matches!(copy_checked(&source, &pending), Err(_refused)));
    LocalFiles::run(whole(&source, text.as_bytes()))?;
    copy_checked(&source, &pending)?;
    assert!(matches!(copy_checked(&source, &pending), Err(_refused)));
    let original = "# local\nclock=24\nprivate=keep\n";
    LocalFiles::run(whole_in_new_file_with_folders(
      &defaults,
      original.as_bytes(),
    ))?;
    let directory = LocalFiles::run(filesystem::open_read_only(&folder))?;
    run_shared(filesystem::try_lock(), &directory)?;
    assert!(matches!(apply_pending(&at, &folder), Err(_busy)));
    assert_eq!(LocalFiles::run(filesystem::read_text(&defaults))?, original);
    assert_eq!(LocalFiles::run(filesystem::read_text(&pending))?, text);
    assert!(LocalFiles::run(configuration::load(&active))?.is_none());
    drop(directory);
    apply_pending(&at, &folder)?;
    assert_eq!(
      LocalFiles::run(configuration::load(&active))?,
      Some(imported)
    );
    assert!(LocalFiles::run(configuration::load(&pending))?.is_none());
    let merged = LocalFiles::run(filesystem::read_text(&defaults))?;
    assert!(merged.starts_with("# local\nclock=12\nprivate=keep\n"));
    Ok(())
  }
}
