use console_core_color::palette::ThemeSettings;
use console_core_never::Never;
use console_panel_user_interface::tasks::Task;
use std::collections::BTreeMap;

pub trait Themes: 'static {
  fn theme() -> Result<ThemeSettings, Never>;

  fn save(settings: &ThemeSettings) -> std::io::Result<()>;

  fn apply_borders(note: &str) -> Result<(), Never>;

  fn reload() -> Result<Task, Never>;

  fn colors(current: &ThemeSettings) -> Result<BTreeMap<String, String>, Never>;
}
