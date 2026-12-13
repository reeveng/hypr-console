use crate::rows::{battery_rows, charge_limit_rows, immediate_power_rows, inactivity_rows};
use console_application_settings_controls::level::{Step, apply_step};
use console_application_settings_controls::rows::{adjustment, computed};
use console_battery::alert_settings::{AlertSettings, levels, set_level};
use console_battery::{Levels, PowerSource, charge_limit::Limit};
use console_battery_alert_settings::LocalAlertSettings;
use console_core_atomic_writes::Effect;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_operating_system_battery::charge_limit::{ChargeLimits, available};
use console_operating_system_battery::{Battery, power_source};
use console_operating_system_battery_local::LocalBattery;
use console_panel_user_interface::page::{Level, Page};
use console_panel_user_interface::running::{background, run_output};

fn guard(step: console_battery::Step) -> Result<Level, Never> {
  adjustment(move |way| {
    let Ok(()) = LocalAlertSettings::run(adjust_guard(step, Step(way)));
  })
}

#[must_use]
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

fn battery_tab() -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(profile) = background(run_output(Program::Powerprofilesctl, &["get"]));

  battery_controls(&profile)
}

struct BatteryStatus {
  guard_levels: Levels,
  charge_limits: Vec<Limit>,
  source: PowerSource,
}

#[must_use]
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

fn battery_controls(
  profile: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(status) = battery_status().run(&mut (LocalAlertSettings, LocalBattery));
  let Ok(mut rows) = battery_rows(Some(profile), status.guard_levels, guard);
  let Ok(limits) = charge_limit_rows(status.charge_limits);
  rows.extend(limits);
  let Ok(inactivity) = inactivity_rows(status.source);
  rows.extend(inactivity);
  Ok(rows)
}

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(asked) = computed(battery_tab);
  let Ok(page) = Page::new(title, asked);

  page.meanwhile(move || {
    let Ok(rows) = immediate_power_rows();

    rows
  })
}

#[cfg(test)]
mod tests {
  use super::page;
  use console_panel_user_interface::page::Rows;

  #[test]
  fn opening_shows_power_actions_while_the_worker_loads_battery_controls() -> Result<(), &'static str> {
    let Ok(battery) = page("Battery");
    let immediate = battery.meanwhile.ok_or("power actions must be available on entry")?;
    let actions: Vec<_> = immediate().into_iter().map(|row| row.says).collect();

    assert_eq!(actions, ["Sleep", "Restart", "Shut Down", "Log Out"]);
    assert!(matches!(battery.rows, Rows::Computed(_)));

    Ok(())
  }
}
