use crate::{learned::Following, size::Size, turning::Turn};
use console_compositor::setup::Output;
use console_core_never::Never;
use console_events::again::Worth;
use console_home_screen::shape::Shape;
use console_night_light::NightShift;
use console_panel_user_interface::page::Row;
use console_program_contract::Command;

pub trait DisplaySettings: 'static {
  fn outputs() -> Result<Vec<Output>, Never>;

  fn cached_outputs() -> Result<Vec<Output>, Never>;

  fn changed(line: &str) -> Result<Worth, Never>;

  fn brightness() -> Result<Option<i32>, Never>;

  fn adjust(step: i32) -> Result<(), Never>;

  fn warmth() -> Result<NightShift, Never>;

  fn following() -> Result<Option<Following>, Never>;

  fn auto_brightness() -> Result<Command, Never>;

  fn night_shift(next: NightShift) -> Result<Command, Never>;

  fn zoom(connector: Option<&str>, size: Size) -> Result<Command, Never>;

  fn rotate(connector: Option<&str>, turn: Turn) -> Result<Command, Never>;

  fn monitor_settings(output: &Output, all: &[Output]) -> Result<Vec<Row>, Never>;

  fn grid(standing: Option<console_screen::Shape>) -> Result<Shape, Never>;

  fn set_grid(shape: Shape) -> Result<(), Never>;
}
