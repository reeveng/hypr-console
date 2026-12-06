use crate::rows::{battery_rows, charge_limit_rows, inactivity_rows};
use console_application_settings_controls::level::{Step, apply_step};
use console_application_settings_controls::rows::{adjustment, computed};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_operating_system_linux::battery::{self, LocalBattery};
use console_panel_user_interface::before::{LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{Level, Page};

fn guard(step: console_battery::Step) -> Result<Level, Never> {
  adjustment(move |way| {
    let Ok(levels) = LocalBattery::run(battery::levels());
    let Ok(at) = levels.at(step);
    let Ok(going) = apply_step(at, Step(way));
    let Ok(_) = LocalBattery::run(battery::set_level(levels, step, going));
  })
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

fn battery_controls(
  profile: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(levels) = LocalBattery::run(battery::levels());
  let Ok(mut rows) = battery_rows(Some(profile), levels, guard);
  let Ok(limits) = charge_limit_rows();
  rows.extend(limits);
  let Ok(source) = LocalBattery::run(battery::power_source());
  let Ok(inactivity) = inactivity_rows(source);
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
