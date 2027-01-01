//! Linux battery observations and controls from power-supply sysfs.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};

use console_core_battery::charging_state;
use console_operating_system_atomic_writes::{
  Effect, LocalFiles,
  filesystem::{self, FileSystem},
};
use console_core_never::Never;
use console_operating_system_battery::charge_limit::{ChargeLimits, Limit};
use console_operating_system_battery::{Battery, Charge, Mains, PowerSource};

mod charge_limit;
mod power;

pub const SUPPLIES: &str = "/sys/class/power_supply";

pub const MAINS: &str = "Mains";

pub const BATTERY: &str = "Battery";

pub struct LocalBattery;

impl LocalBattery {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Battery for LocalBattery {
  fn mains(&mut self) -> Result<Mains, Never> {
    mains_at(Path::new(SUPPLIES), &mut LocalFiles)
  }

  fn charge(&mut self) -> Result<Charge, Never> {
    charge_at(Path::new(SUPPLIES), &mut LocalFiles)
  }

  fn power_source(&mut self) -> Result<PowerSource, Never> {
    LocalFiles::run(power::source_at(Path::new(SUPPLIES)))
  }
}

impl ChargeLimits for LocalBattery {
  type Error = io::Error;

  fn adjustable_limits(&mut self) -> Result<Vec<Limit>, Never> {
    LocalFiles::run(charge_limit::available_at(Path::new(SUPPLIES)))
  }

  fn set_limit(&mut self, battery: &str, value: u8) -> io::Result<()> {
    LocalFiles::run(charge_limit::set_at(Path::new(SUPPLIES), battery, value))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn first_system_battery() -> impl Effect<Option<PathBuf>, Never, LocalBattery> {
  |_: &mut LocalBattery| {
    let Ok(batteries) = power::system_batteries_at(Path::new(SUPPLIES), &mut LocalFiles);

    Ok(batteries.into_iter().next())
  }
}

fn mains_at(root: &Path, files: &mut impl FileSystem) -> Result<Mains, Never> {
  let supplies = match filesystem::read_directory(root).run(files) {
    Ok(supplies) => supplies,
    Err(_this_machine_says_nothing_about_its_supplies) => return Ok(Mains::NothingToAsk),
  };
  let mut found = Mains::NothingToAsk;

  for supply in supplies.flatten() {
    let at = supply.path();

    let kind = match filesystem::read_text(at.join("type")).run(files) {
      Ok(kind) => kind,
      Err(_not_a_supply_that_says_what_it_is) => continue,
    };

    match kind.trim() {
      MAINS => {}
      _ => continue,
    }

    let online = match filesystem::read_text(at.join("online")).run(files) {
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

fn charge_at(root: &Path, files: &mut impl FileSystem) -> Result<Charge, Never> {
  let Ok(mains) = mains_at(root, files);
  let Ok(batteries) = power::system_batteries_at(root, files);

  for at in batteries {
    let (capacity, status) = match (
      filesystem::read_text(at.join("capacity")).run(files),
      filesystem::read_text(at.join("status")).run(files),
    ) {
      (Ok(capacity), Ok(status)) => (capacity, status),
      (Err(_unreadable), _) | (_, Err(_unreadable)) => continue,
    };

    let percentage = capacity.trim();

    let percent = match percentage.parse::<i32>() {
      Ok(percent) => Some(percent),
      Err(fault) => {
        console_core_logging::warn!("console-battery: the battery said {percentage:?}: {fault}");

        None
      }
    };
    let Ok(filling) = charging_state(mains, status.trim());

    return Ok(Charge { percent, filling });
  }

  Ok(Charge::default())
}
