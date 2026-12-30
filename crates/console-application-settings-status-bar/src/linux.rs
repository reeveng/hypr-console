use crate::StatusBar;
use console_application_settings_controls::Linux;
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_status_bar::preferences;
use console_status_bar::{applets, preferences::Preferences};
use std::path::{Path, PathBuf};

impl StatusBar for Linux {
  fn location() -> Result<Option<PathBuf>, Never> {
    preferences::path()
  }

  fn catalogue() -> Result<Vec<applets::Applet>, Never> {
    let Ok(folders) = applets::folders();
    let Ok(applications) = LocalPlaces::run(console_core_places::applications());
    applets::discover(&folders, &applications)
  }

  fn preferences(at: &Path) -> std::io::Result<Preferences> {
    Preferences::load(at)
  }

  fn update(at: &Path, change: impl FnOnce(&mut Preferences)) -> std::io::Result<()> {
    Preferences::update(at, change)
  }
}
