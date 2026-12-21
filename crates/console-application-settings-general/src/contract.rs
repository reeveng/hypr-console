use crate::defaults;
use console_application_settings_controls::Reading;
use console_compositor::quick_workspace::{Assignment, Workspaces};
use console_core_never::Never;
use console_default_applications::{clock::Clock, editors::Application};
use console_panel_user_interface::page::{Handler, Row};
use console_program_contract::Command;

pub trait General: 'static {
  fn zones() -> Result<Vec<String>, Never>;

  fn zone(reading: Reading) -> Result<Option<String>, Never>;

  fn hostname(reading: Reading) -> Result<String, Never>;

  fn rename(name: &str) -> Result<Command, Never>;

  fn set_zone(zone: &str) -> Result<Command, Never>;

  fn clock() -> Result<Clock, Never>;

  fn set_clock(next: Clock) -> Result<(), Never>;

  fn engine() -> Result<String, Never>;

  fn set_engine(key: &str) -> Result<(), Never>;

  fn engine_command(engine: &str) -> Result<Command, Never>;

  fn applications() -> Result<Vec<Application>, Never>;

  fn opening(kind: &defaults::Kind, applications: &[Application]) -> Result<String, Never>;

  fn set_default(kind: &defaults::Kind, id: &str) -> Result<(), Never>;

  fn buttons() -> Result<Handler, Never>;

  fn game() -> Result<Handler, Never>;

  fn workspace_names() -> Result<Vec<String>, Never>;

  fn workspaces() -> std::io::Result<Workspaces>;

  fn save_workspace(assignment: &Assignment) -> Result<(), Never>;

  fn search_sources() -> Result<Vec<Row>, Never>;

  fn placement() -> Result<Option<Row>, Never>;

  fn pointer() -> Result<Vec<Row>, Never>;

  fn about() -> Result<Vec<Row>, Never>;
}
