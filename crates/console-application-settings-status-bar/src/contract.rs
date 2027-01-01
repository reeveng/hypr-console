use console_core_never::Never;
use console_device_status_bar_configuration::{applets, preferences::Preferences};
use std::path::{Path, PathBuf};

pub trait StatusBar: 'static {
  fn location() -> Result<Option<PathBuf>, Never>;

  fn catalogue() -> Result<Vec<applets::Applet>, Never>;

  fn preferences(at: &Path) -> std::io::Result<Preferences>;

  fn update(at: &Path, change: impl FnOnce(&mut Preferences)) -> std::io::Result<()>;
}
