use crate::rows::{
  charge_limit_rows, dwindling, inactivity_rows_with, power_modes, power_rows_with,
};
use console_application_settings_controls::{
  Freshness, Reading,
  level::Step,
  rows::{adjustment, previewed, unavailable},
};
use console_core_never::Never;
use console_panel_user_interface::page::{Level, Page, Row};

fn guard<P: crate::PowerSettings>(step: console_core_battery::Step) -> Result<Level, Never> {
  adjustment(move |way| {
    let Ok(()) = P::guard(step, Step(way));
  })
}

fn battery_controls<P: crate::PowerSettings>(reading: Reading) -> Result<Vec<Row>, Never> {
  let Ok((freshness, profile)) = P::profile(reading);
  let Ok(mut rows) = power_rows_with::<P>();
  let Ok(modes) = match freshness {
    Freshness::Preview | Freshness::Current => power_modes::<P>(profile),
    Freshness::Unavailable => unavailable(
      "Power mode",
      profile.map(|mode| {
        let Ok(label) = mode.label();
        label
      }),
    ),
  };
  rows.extend(modes);

  match reading {
    Reading::Cached => return Ok(rows),
    Reading::Fresh => {}
  }

  let Ok(crate::BatteryStatus {
    guard_levels,
    charge_limits,
    source,
  }) = P::battery();
  let Ok(alerts) = dwindling(guard_levels, guard::<P>);
  rows.extend(alerts);
  let Ok(controls) = charge_limit_rows::<P>(charge_limits);
  rows.extend(controls);
  let Ok(sleep) = P::adaptive_sleep(source);
  rows.extend(sleep);
  let Ok(inactivity) = inactivity_rows_with::<P>(source);
  rows.extend(inactivity);
  Ok(rows)
}

pub fn page(title: &str) -> Result<Page, Never> {
  page_with::<console_application_settings_controls::Linux>(title)
}

pub fn page_with<P: crate::PowerSettings>(title: &str) -> Result<Page, Never> {
  let Ok(page) = previewed(title, battery_controls::<P>);
  page.with_subscription(
    console_program_contract::EventGroup::Battery,
    console_device_events_client::again::always,
  )
}

#[cfg(test)]
mod tests {
  use super::page;
  use console_panel_user_interface::page::Rows;

  #[test]
  fn opening_shows_power_actions_while_the_worker_loads_battery_controls()
  -> Result<(), &'static str> {
    let Ok(battery) = page("Battery");
    let immediate = battery
      .meanwhile
      .ok_or("power actions must be available on entry")?;
    let actions: Vec<_> = immediate().into_iter().map(|row| row.says).collect();

    assert!(actions.starts_with(&[
      "Sleep".to_owned(),
      "Restart".to_owned(),
      "Shut Down".to_owned(),
      "Log Out".to_owned(),
    ]));
    assert!(matches!(battery.rows, Rows::Computed(_)));

    Ok(())
  }

  #[test]
  fn cached_power_mode_is_selected_in_the_preview() {
    let Ok(rows) = crate::rows::power_modes::<console_application_settings_controls::Linux>(
      Some(crate::power_profile::Profile::Balanced),
    );
    let Ok(label) = crate::power_profile::Profile::Balanced.label();
    let chosen = rows.iter().find_map(|row| row.choices.as_ref());
    assert_eq!(
      chosen.and_then(|modes| {
        let Ok(index) = console_core_number_conversion::index(modes.chosen);
        modes.said.get(index).map(String::as_str)
      }),
      Some(label.as_str())
    );
  }
}
