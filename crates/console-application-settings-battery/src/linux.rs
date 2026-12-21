use crate::{BatteryStatus, PowerSettings};
use crate::{power::Request, power_profile::Profile};
use console_application_settings_controls::Linux;
use console_application_settings_controls::level::apply_step;
use console_application_settings_controls::{Freshness, Reading, level::Step};
use console_battery::PowerSource;
use console_battery::alert_settings::{AlertSettings, levels, set_level};
use console_battery_alert_settings::LocalAlertSettings;
use console_core_atomic_writes::Effect;
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_lock_screen::LocalPreferences;
use console_lock_screen::{
  LockScreen,
  idle::{self, Delay},
};
use console_operating_system_battery::charge_limit::{ChargeLimits, available};
use console_operating_system_battery::{Battery, power_source};
use console_operating_system_battery_local::LocalBattery;
use console_panel_user_interface::before::{LocalObservations, keep, last, query};
use console_panel_user_interface::page::Row;
use console_program_contract::Command;

const POWER_MODE: &str = "power mode";

impl PowerSettings for Linux {
  fn profile(reading: Reading) -> Result<(Freshness, Option<Profile>), Never> {
    let profile = |name: &str| {
      Profile::ALL
        .into_iter()
        .find(|mode| mode.written() == Ok(name))
    };

    reading.snapshot(
      "power mode",
      || {
        let name = LocalObservations::run(query(Program::Powerprofilesctl, &["get"]))?;
        let current = profile(&name).ok_or(std::io::ErrorKind::InvalidData)?;
        let Ok(()) = LocalObservations::run(keep(POWER_MODE, name.as_bytes()));

        Ok(Some(current))
      },
      || {
        let Ok(name) = LocalObservations::run(last(POWER_MODE));
        Ok(profile(&name))
      },
    )
  }

  fn set_profile(profile: Profile) -> Result<Command, Never> {
    let Ok(name) = profile.written();
    Command::external(Program::Powerprofilesctl, &["set", name])
  }

  fn battery() -> Result<BatteryStatus, Never> {
    battery_status().run(&mut (LocalAlertSettings, LocalBattery))
  }

  fn guard(step: console_battery::Step, direction: Step) -> Result<(), Never> {
    LocalAlertSettings::run(adjust_guard(step, direction))
  }

  fn charge_limit(battery: &str, percent: u8) -> Result<Command, Never> {
    Command::internal(
      InternalProgram::Battery,
      &[
        console_battery::charge_limit::COMMAND,
        battery,
        &percent.to_string(),
      ],
    )
  }

  fn power(request: Request) -> Result<Row, Never> {
    crate::power::row(request)
  }

  fn lock_screen() -> Result<LockScreen, Never> {
    LocalPreferences::run(console_lock_screen::current())
  }

  fn adaptive_sleep(source: PowerSource) -> Result<Vec<Row>, Never> {
    crate::adaptive_sleep::rows(source)
  }

  fn delay(action: idle::Action, profile: idle::Profile) -> Result<Delay, Never> {
    LocalPreferences::run(action.delay(profile))
  }

  fn set_delay(action: idle::Action, profile: idle::Profile, delay: Delay) -> Result<(), Never> {
    LocalPreferences::run(action.choose(profile, delay))
  }

  fn on_suspend() -> Result<LockScreen, Never> {
    LocalPreferences::run(idle::on_suspend())
  }

  fn set_suspend(chosen: LockScreen) -> Result<(), Never> {
    LocalPreferences::run(idle::choose_on_suspend(chosen))
  }
}

#[must_use = "this effect does nothing until it is run"]
fn adjust_guard<Dependency: AlertSettings>(
  step: console_battery::Step,
  direction: Step,
) -> impl Effect<(), Never, Dependency> {
  move |service: &mut Dependency| {
    let Ok(current) = levels().run(service);
    let Ok(at) = current.at(step);
    let Ok(going) = apply_step(at, direction);
    let Ok(_) = set_level(current, step, going).run(service);

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
fn battery_status<Settings: AlertSettings, Provider: Battery + ChargeLimits>()
-> impl Effect<BatteryStatus, Never, (Settings, Provider)> {
  |(settings, battery): &mut (Settings, Provider)| {
    let Ok(guard_levels) = levels().run(settings);
    let Ok(charge_limits) = available().run(battery);
    let Ok(source) = power_source().run(battery);

    Ok(BatteryStatus {
      guard_levels,
      charge_limits,
      source,
    })
  }
}
