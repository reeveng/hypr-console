//! Desktop actions for saved browser downloads.

use std::io;
use std::path::{Path, PathBuf};

use console_applications::service::{self, Trash};
use console_browser_downloads::DownloadServices;
use console_core_external_programs::LocalPrograms;
use console_default_applications::opening;
use console_operating_system_linux::{Effect, gio::Gio};
use console_waiting::clock::SystemMonotonicClock;

pub(crate) use console_browser_downloads::{Id, LocalDownloads, Staging, folder, locate, stored};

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
    effect.run(&mut Self {
      downloads: LocalDownloads::default(),
      bus: opening::LocalBus,
      trash: Gio(LocalPrograms),
    })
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
    let Ok(mut command) = opening::command(path.as_os_str());
    let child = console_program_lifetime::let_go().run(&mut command)?;
    let Ok(()) =
      console_operating_system_linux::program_runtime::commands::reap_in_background(child);
    Ok(())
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
