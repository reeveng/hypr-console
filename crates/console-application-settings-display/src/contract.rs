use crate::{learned::Following, size::Size, turning::Turn};
use console_compositor::setup::Output;
use console_core_controls::Slider;
use console_core_never::Never;
use console_device_events_client::again::Worth;
use console_application_home_screen::shape::Shape;
use console_night_light_client::NightShift;
use console_panel_user_interface::page::Row;
use console_program_contract::Command;

pub struct Shown {
  pub points: i32,
  pub standing: Slider,
}

pub trait DisplaySettings: 'static {
  fn outputs() -> Result<Vec<Output>, Never>;

  fn cached_outputs() -> Result<Vec<Output>, Never>;

  fn changed(line: &str) -> Result<Worth, Never>;

  fn brightness() -> Result<Option<Shown>, Never>;

  fn adjust(step: i32) -> Result<(), Never>;

  fn brightness_limits() -> Result<crate::screen::Limits, Never>;

  fn adjust_limit(control: crate::screen::Control, by: i32) -> Result<(), Never>;

  fn warmth() -> Result<NightShift, Never>;

  fn following() -> Result<Option<Following>, Never>;

  fn auto_brightness() -> Result<Command, Never>;

  fn night_shift(next: NightShift) -> Result<Command, Never>;

  fn night_schedule() -> Result<console_night_light_client::Schedule, Never>;

  fn edit_night_schedule(
    field: console_night_light_client::Field,
    next: console_night_light_client::Schedule,
  ) -> Result<Command, Never>;

  fn zoom(connector: Option<&str>, size: Size) -> Result<Command, Never>;

  fn rotate(connector: Option<&str>, turn: Turn) -> Result<Command, Never>;

  fn monitor_settings(output: &Output, all: &[Output]) -> Result<Vec<Row>, Never>;

  fn grid(standing: Option<console_device_screen::Shape>) -> Result<Shape, Never>;

  fn set_grid(shape: Shape) -> Result<(), Never>;
}
