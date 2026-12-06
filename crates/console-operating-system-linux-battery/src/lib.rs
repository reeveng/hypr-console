//! Linux power-supply sysfs and the persisted battery settings.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_atomic_writes::LocalFiles;
use console_defaults::LocalDefaults;
use std::io;
use std::path::{Path, PathBuf};

use console_battery::{CHARGING, FULL, Levels, Mains, PowerSource, Step, UnreadLevel};
use console_core_atomic_writes::Effect;
use console_core_never::Never;

pub mod charge_limit;
mod power;

pub const SUPPLIES: &str = "/sys/class/power_supply";

pub const MAINS: &str = "Mains";

pub const BATTERY: &str = "Battery";

pub trait Service {
  fn levels(&mut self) -> Result<Levels, Never>;

  fn save_level(&mut self, step: Step, level: i32) -> Result<(), Never>;

  fn mains(&mut self) -> Result<Mains, Never>;

  fn charge(&mut self) -> Result<String, Never>;

  fn power_source(&mut self) -> Result<PowerSource, Never>;

  fn first_system_battery(&mut self) -> Result<Option<PathBuf>, Never>;

  fn adjustable_limits(&mut self) -> Result<Vec<charge_limit::Limit>, Never>;

  fn set_limit(&mut self, battery: &str, value: u8) -> io::Result<()>;
}

pub struct LocalBattery;

impl LocalBattery {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl Service for LocalBattery {
  fn levels(&mut self) -> Result<Levels, Never> {
    configured_levels()
  }

  fn save_level(&mut self, step: Step, level: i32) -> Result<(), Never> {
    let Ok(key) = step.key();

    LocalDefaults::run(console_defaults::set(console_defaults::Setting {
      key,
      value: &level.to_string(),
    }))
  }

  fn mains(&mut self) -> Result<Mains, Never> {
    mains_at(Path::new(SUPPLIES))
  }

  fn charge(&mut self) -> Result<String, Never> {
    charge_at(Path::new(SUPPLIES))
  }

  fn power_source(&mut self) -> Result<PowerSource, Never> {
    power::source_at(Path::new(SUPPLIES))
  }

  fn first_system_battery(&mut self) -> Result<Option<PathBuf>, Never> {
    let Ok(batteries) = power::system_batteries_at(Path::new(SUPPLIES));

    Ok(batteries.into_iter().next())
  }

  fn adjustable_limits(&mut self) -> Result<Vec<charge_limit::Limit>, Never> {
    charge_limit::available_at(Path::new(SUPPLIES))
  }

  fn set_limit(&mut self, battery: &str, value: u8) -> io::Result<()> {
    charge_limit::set_at(Path::new(SUPPLIES), battery, value)
  }
}

#[must_use]
pub fn levels<ServiceProvider: Service>() -> impl Effect<Levels, Never, ServiceProvider> {
  ServiceProvider::levels
}

fn configured_levels() -> Result<Levels, Never> {
  let at = LocalDefaults::run(console_defaults::where_())?;

  let said = match at.map(|settings_path| {
    LocalFiles::run(console_core_atomic_writes::text_or_empty(&settings_path))
  }) {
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

#[must_use]
pub fn set_level<ServiceProvider: Service>(
  levels: Levels,
  step: Step,
  level: i32,
) -> impl Effect<Levels, Never, ServiceProvider> {
  move |service: &mut ServiceProvider| {
    let Ok(moved) = levels.with(step, level);
    let Ok(at) = moved.at(step);
    let Ok(()) = service.save_level(step, at);

    Ok(moved)
  }
}

#[must_use]
pub fn mains<ServiceProvider: Service>() -> impl Effect<Mains, Never, ServiceProvider> {
  ServiceProvider::mains
}

#[must_use]
pub fn power_source<ServiceProvider: Service>() -> impl Effect<PowerSource, Never, ServiceProvider>
{
  ServiceProvider::power_source
}

#[must_use]
pub fn first_system_battery<ServiceProvider: Service>()
-> impl Effect<Option<PathBuf>, Never, ServiceProvider> {
  ServiceProvider::first_system_battery
}

fn mains_at(root: &Path) -> Result<Mains, Never> {
  let supplies = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(root),
  ) {
    Ok(supplies) => supplies,
    Err(_this_machine_says_nothing_about_its_supplies) => return Ok(Mains::NothingToAsk),
  };
  let mut found = Mains::NothingToAsk;

  for supply in supplies.flatten() {
    let at = supply.path();

    let kind = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at.join("type")),
    ) {
      Ok(kind) => kind,
      Err(_not_a_supply_that_says_what_it_is) => continue,
    };

    match ::core::primitive::bool::then_some(kind.trim() == MAINS, ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => continue,
    }

    let online = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at.join("online")),
    ) {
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

#[must_use]
pub fn charge<ServiceProvider: Service>() -> impl Effect<String, Never, ServiceProvider> {
  ServiceProvider::charge
}

fn charge_at(root: &Path) -> Result<String, Never> {
  let Ok(mains) = mains_at(root);
  let Ok(cable) = mains.word();
  let Ok(batteries) = power::system_batteries_at(root);

  let found = batteries.into_iter().find_map(|at| {
    let (capacity, status) = match (
      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_text(at.join("capacity")),
      ),
      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_text(at.join("status")),
      ),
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
  });

  Ok(match found {
    Some(said) => said,
    None => String::new(),
  })
}
