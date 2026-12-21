use crate::{power::Request, power_profile::Profile};
use console_application_settings_controls::{Freshness, Reading, level::Step};
use console_battery::{Levels, PowerSource, charge_limit::Limit};
use console_core_never::Never;
use console_lock_screen::{
  LockScreen,
  idle::{self, Delay},
};
use console_panel_user_interface::page::Row;
use console_program_contract::Command;

pub struct BatteryStatus {
  pub guard_levels: Levels,
  pub charge_limits: Vec<Limit>,
  pub source: PowerSource,
}

pub trait PowerSettings: console_application_settings_security::LockTiming {
  fn profile(reading: Reading) -> Result<(Freshness, Option<Profile>), Never>;

  fn set_profile(profile: Profile) -> Result<Command, Never>;

  fn battery() -> Result<BatteryStatus, Never>;

  fn guard(step: console_battery::Step, direction: Step) -> Result<(), Never>;

  fn charge_limit(battery: &str, percent: u8) -> Result<Command, Never>;

  fn power(request: Request) -> Result<Row, Never>;

  fn lock_screen() -> Result<LockScreen, Never>;

  fn adaptive_sleep(source: PowerSource) -> Result<Vec<Row>, Never>;

  fn delay(action: idle::Action, profile: idle::Profile) -> Result<Delay, Never>;

  fn set_delay(action: idle::Action, profile: idle::Profile, delay: Delay) -> Result<(), Never>;

  fn on_suspend() -> Result<LockScreen, Never>;

  fn set_suspend(chosen: LockScreen) -> Result<(), Never>;
}
