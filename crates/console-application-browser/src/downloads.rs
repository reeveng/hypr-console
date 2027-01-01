//! Desktop actions for saved browser downloads.

use std::io;
use std::path::{Path, PathBuf};

use console_device_applications::service::{self, Trash};
use console_browser_downloads::DownloadServices;
use console_device_external_programs::LocalPrograms;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_device_default_applications::opening;
use console_operating_system::{Effect, gio::Gio};
use console_operating_system_waiting::clock::SystemMonotonicClock;

#[cfg(test)]
pub(crate) use console_browser_downloads::Staging;
pub(crate) use console_browser_downloads::{Id, LocalDownloads, folder, locate, stored};

pub(crate) trait DownloadActions {
  type Downloads: DownloadServices;
  type Trash: Trash<Target = Path, Error = io::Error>;

  fn downloads(&mut self) -> &mut Self::Downloads;

  fn trash(&mut self) -> &mut Self::Trash;

  fn show_item(&mut self, path: &Path) -> io::Result<()>;

  fn open(&mut self, path: &Path) -> io::Result<()>;
}

pub(crate) struct LocalDownloadActions {
  downloads: LocalDownloads,
  bus: opening::LocalBus,
  trash: Gio,
}

impl LocalDownloadActions {
  pub(crate) fn run<Value, Error>(
    effect: impl Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub(crate) fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| {
      Ok(Self {
        downloads: LocalDownloads::default(),
        bus: opening::LocalBus,
        trash: Gio(LocalPrograms),
      })
    }
  }
}

impl DownloadActions for LocalDownloadActions {
  type Downloads = LocalDownloads;
  type Trash = Gio;

  fn downloads(&mut self) -> &mut Self::Downloads {
    &mut self.downloads
  }

  fn trash(&mut self) -> &mut Self::Trash {
    &mut self.trash
  }

  fn show_item(&mut self, path: &Path) -> io::Result<()> {
    opening::show_item(path, &SystemMonotonicClock).run(&mut self.bus)
  }

  fn open(&mut self, path: &Path) -> io::Result<()> {
    use console_operating_system_atomic_writes::{LocalFiles, filesystem};
    let target = LocalFiles::run(filesystem::link_metadata(path))?;
    path
      .is_absolute()
      .then_some(())
      .ok_or(io::ErrorKind::NotADirectory)?;
    target
      .is_dir()
      .then_some(())
      .ok_or(io::ErrorKind::NotADirectory)?;
    let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Files.command());
    command.arg(path);
    console_operating_system::program_runtime::commands::spawn_in_background()
      .run(&mut command)
      .map(drop)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn open_in_desktop<Dependency: DownloadActions>(
  path: PathBuf,
) -> impl Effect<(), io::Error, Dependency> {
  move |actions: &mut Dependency| actions.open(&path)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn reveal<'download, Dependency: DownloadActions>(
  root: &'download Path,
  id: &'download Id,
) -> impl Effect<(), io::Error, Dependency> + 'download {
  move |actions: &mut Dependency| reveal_download(root, id, actions)
}

fn reveal_download(root: &Path, id: &Id, actions: &mut impl DownloadActions) -> io::Result<()> {
  let path = locate(root, id).run(actions.downloads())?;

  match actions.show_item(&path) {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::debug!("selecting download in the file manager: {fault}");
      open_in_desktop(root.join(id)).run(actions)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn trash<'download, Dependency: DownloadActions>(
  root: &'download Path,
  id: &'download Id,
) -> impl Effect<(), io::Error, Dependency> + 'download {
  move |actions: &mut Dependency| {
    let target = console_browser_downloads::trash_target(root, id).run(actions.downloads())?;

    service::trash(target.as_path()).run(actions.trash())
  }
}
