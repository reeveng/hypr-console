use crate::rows::{battery_rows, charge_limit_rows, inactivity_rows};
use console_application_settings_controls::level::{Step, apply_step};
use console_application_settings_controls::rows::{adjustment, computed};
use console_battery::{Levels, PowerSource, charge_limit::Limit};
use console_core_atomic_writes::Effect;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_operating_system_linux::battery::{self, LocalBattery, Service};
use console_panel_user_interface::before::{LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{Level, Page};

fn guard(step: console_battery::Step) -> Result<Level, Never> {
  adjustment(move |way| {
    let Ok(()) = LocalBattery::run(adjust_guard(step, Step(way)));
  })
}

#[must_use]
fn adjust_guard<Dependency: Service>(
  step: console_battery::Step,
  direction: Step,
) -> impl Effect<(), Never, Dependency> {
  move |service: &mut Dependency| {
    let Ok(levels) = battery::levels().run(service);
    let Ok(at) = levels.at(step);
    let Ok(going) = apply_step(at, direction);
    let Ok(_) = battery::set_level(levels, step, going).run(service);

    Ok(())
  }
}

const PROFILE: &str = "power profile";

fn battery_tab() -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(profile) =
    LocalObservations::run(run_and_note(PROFILE, Program::Powerprofilesctl, &["get"]));

  battery_controls(&profile)
}

fn battery_meanwhile() -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(profile) = LocalObservations::run(last(PROFILE));

  battery_controls(&profile)
}

struct BatteryStatus {
  guard_levels: Levels,
  charge_limits: Vec<Limit>,
  source: PowerSource,
}

#[must_use]
fn battery_status<Dependency: Service>() -> impl Effect<BatteryStatus, Never, Dependency> {
  |service: &mut Dependency| {
    let Ok(guard_levels) = battery::levels().run(service);
    let Ok(charge_limits) = battery::charge_limit::available().run(service);
    let Ok(source) = battery::power_source().run(service);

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
  let Ok(status) = LocalBattery::run(battery_status());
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
    let Ok(rows) = battery_meanwhile();

    rows
  })
}
