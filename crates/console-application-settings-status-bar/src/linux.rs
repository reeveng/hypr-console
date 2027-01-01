use crate::StatusBar;
use console_application_settings_controls::Linux;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_device_status_bar_configuration::preferences;
use console_device_status_bar_configuration::{applets, preferences::Preferences};
use std::path::{Path, PathBuf};

impl StatusBar for Linux {
  fn location() -> Result<Option<PathBuf>, Never> {
    preferences::path()
  }

  fn catalogue() -> Result<Vec<applets::Applet>, Never> {
    let Ok(folders) = applets::folders();
    let Ok(applications) = LocalPlaces::run(console_device_locations::applications());
    applets::discover(&folders, &applications)
  }

  fn preferences(at: &Path) -> std::io::Result<Preferences> {
    Preferences::load(at)
  }

  fn update(at: &Path, change: impl FnOnce(&mut Preferences)) -> std::io::Result<()> {
    Preferences::update(at, change)
  }
}
