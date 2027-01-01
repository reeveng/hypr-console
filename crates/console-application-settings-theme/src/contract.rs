use console_core_color::palette::ThemeSettings;
use console_core_never::Never;
use console_panel_user_interface::tasks::Task;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Borders {
  Applied,
  Unavailable,
  Deferred,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowUp {
  PackWeb,
  RestartServices,
}

pub trait Themes: Default + 'static {
  fn theme(&mut self) -> Result<ThemeSettings, Never>;

  fn save(&mut self, settings: &ThemeSettings) -> std::io::Result<()>;

  fn unsaved(&mut self, fault: &std::io::Error) -> Result<(), Never>;

  fn wear(&mut self) -> Result<(), console_operating_system_palette::wear::WearError>;

  fn borders(&mut self) -> Result<Borders, Never>;

  fn task(&mut self, work: FollowUp) -> Result<Task, Never>;

  fn colors(&mut self, current: &ThemeSettings) -> Result<BTreeMap<String, String>, Never>;
}
