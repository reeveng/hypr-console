use console_application_settings_controls::Reading;
use console_core_never::Never;
use console_panel_user_interface::page::{Handler, Showing};
use console_wallpaper::{
  choose::{Set, Wanted},
  rules,
};

pub trait Wallpaper: 'static {
  fn current(reading: Reading) -> Result<String, Never>;

  fn pictures() -> Result<Vec<String>, Never>;

  fn scenes() -> Result<Vec<String>, Never>;

  fn collection() -> Result<Option<Set>, Never>;

  fn choice() -> Result<Wanted, Never>;

  fn choose(showing: &dyn Showing, wanted: &Wanted, message: &str) -> Result<(), Never>;

  fn rule(name: &str) -> Result<Option<rules::Rule>, Never>;

  fn reset_rule(name: &str) -> std::io::Result<()>;

  fn save_rule(name: &str, rule: &rules::Rule) -> std::io::Result<()>;

  fn dropped() -> Result<u32, Never>;

  fn jobs() -> std::io::Result<Vec<console_program_contract::background_job::Work>>;

  fn browse() -> Result<Handler, Never>;
}
