//! Linux power-supply sysfs and the persisted battery settings.

#![cfg(target_os = "linux")]

use console_battery::{CHARGING, FULL, Levels, Mains, PowerSource, Step, UnreadLevel};
use console_core_never::Never;

pub mod charge_limit;
mod power;
pub use power::power_source;

pub const SUPPLIES: &str = "/sys/class/power_supply";

pub const MAINS: &str = "Mains";

pub const BATTERY: &str = "Battery";

pub fn levels() -> Result<Levels, Never> {
  let at = console_defaults::where_()?;

  let said =
    match at.map(|settings_path| console_core_atomic_writes::text_or_empty(&settings_path)) {
      Some(Ok(said)) => said,
      None => String::new(),
      Some(Err(fault)) => {
        console_core_logging::warn!("console-battery: {fault}");

        String::new()
      }
    };

  parse_levels(&said)
}

pub fn parse_levels(said: &str) -> Result<Levels, Never> {
  Levels::read_reporting(said, |UnreadLevel { key, value, fault }| {
    console_core_logging::warn!("console-battery: {key}: {value:?}: {fault}");
  })
}

pub fn set_level(levels: Levels, step: Step, level: i32) -> Result<Levels, Never> {
  let moved = levels.with(step, level)?;
  let key = step.key()?;
  let at = moved.at(step)?;

  console_defaults::set(console_defaults::Setting {
    key,
    value: &at.to_string(),
  })?;

  Ok(moved)
}

pub fn mains() -> Result<Mains, Never> {
  let supplies = match std::fs::read_dir(SUPPLIES) {
    Ok(supplies) => supplies,
    Err(_this_machine_says_nothing_about_its_supplies) => return Ok(Mains::NothingToAsk),
  };
  let mut found = Mains::NothingToAsk;

  for supply in supplies.flatten() {
    let at = supply.path();

    let kind = match std::fs::read_to_string(at.join("type")) {
      Ok(kind) => kind,
      Err(_not_a_supply_that_says_what_it_is) => continue,
    };

    match ::core::primitive::bool::then_some(kind.trim() == MAINS, ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => continue,
    }

    let online = match std::fs::read_to_string(at.join("online")) {
      Ok(online) => online,
      Err(_a_mains_supply_that_will_not_say) => continue,
    };

    match online.trim() {
      "1" => return Ok(Mains::On),
      _not_this_one => found = Mains::Off,
    }
  }

  Ok(found)
}

pub fn charge() -> Result<String, Never> {
  let Ok(mains) = mains();
  let Ok(cable) = mains.word();

  let supplies = match std::fs::read_dir(SUPPLIES) {
    Ok(supplies) => supplies,
    Err(_unreadable) => return Ok(String::new()),
  };

  let found = supplies
    .flatten()
    .map(|supply| supply.path())
    .filter(|at| {
      at.file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"BAT"))
    })
    .filter_map(|at| {
      let (capacity, status) = match (
        std::fs::read_to_string(at.join("capacity")),
        std::fs::read_to_string(at.join("status")),
      ) {
        (Ok(capacity), Ok(status)) => (capacity, status),
        (Err(_unreadable), _) | (_, Err(_unreadable)) => return None,
      };

      let percentage = capacity.trim();

      match percentage.parse::<i32>() {
        Ok(_) => {}
        Err(fault) => {
          console_core_logging::warn!("console-battery: the battery said {percentage:?}: {fault}")
        }
      }

      Some(format!("{percentage} {cable} {}", status.trim()))
    })
    .next();

  Ok(match found {
    Some(said) => said,
    None => String::new(),
  })
}
