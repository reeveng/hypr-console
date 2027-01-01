//! Interprets the kernel's battery and external-power attributes.

use std::cmp::Ordering;
use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{
  Effect,
  filesystem::{self, FileSystem},
};
use console_core_never::Never;

use console_core_battery::{CHARGING, FULL};

use crate::{BATTERY, MAINS, PowerSource};

pub(crate) fn system_batteries_at(
  root: &Path,
  files: &mut impl FileSystem,
) -> Result<Vec<PathBuf>, Never> {
  let entries = match filesystem::read_directory(root).run(files) {
    Ok(entries) => entries,
    Err(_supply_directory_unavailable) => return Ok(Vec::new()),
  };
  let mut batteries = Vec::new();

  for at in entries.flatten().map(|entry| entry.path()) {
    let Ok(supply) = supply_at(&at, files);

    match supply {
      Supply::SystemBattery => batteries.push(at),
      Supply::ExternalPower | Supply::Other => {}
    }
  }

  batteries.sort();

  Ok(batteries)
}

pub(crate) enum Supply {
  SystemBattery,
  ExternalPower,
  Other,
}

pub(crate) fn supply_at(at: &Path, files: &mut impl FileSystem) -> Result<Supply, Never> {
  let Ok(scope) = system_supply(at, files);

  match scope {
    SystemSupply::System => {}
    SystemSupply::Peripheral => return Ok(Supply::Other),
  }

  let Ok(reported) = reading(at, Attribute::Type, files);
  let kind = match reported {
    Reading::Value(kind) => kind,
    Reading::Absent | Reading::Invalid => return Ok(Supply::Other),
  };

  Ok(match kind.as_str() {
    BATTERY => {
      let Ok(presence) = present(at, files);

      match presence {
        Presence::Present => Supply::SystemBattery,
        Presence::Absent => Supply::Other,
      }
    }
    MAINS | "USB" | "USB_DCP" | "USB_CDP" | "USB_ACA" | "USB_C" | "USB_PD" | "USB_PD_DRP"
    | "Wireless" => Supply::ExternalPower,
    _ => Supply::Other,
  })
}

enum Battery {
  None,
  Present,
  OnCable,
}

enum ExternalPower {
  Unknown,
  Offline,
  Online,
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn source_at<Files: FileSystem>(
  supplies: &Path,
) -> impl Effect<PowerSource, Never, Files> {
  move |files: &mut Files| source(supplies, files)
}

fn source(supplies: &Path, files: &mut impl FileSystem) -> Result<PowerSource, Never> {
  let entries = match filesystem::read_directory(supplies).run(files) {
    Ok(entries) => entries,
    Err(_supply_directory_unavailable) => return Ok(PowerSource::WithoutBattery),
  };
  let mut battery = Battery::None;
  let mut external = ExternalPower::Unknown;

  for entry in entries.flatten() {
    let at = entry.path();
    let Ok(supply) = supply_at(&at, files);

    match supply {
      Supply::SystemBattery => {
        let Ok(next) = observe_battery(&at, battery, files);
        battery = next;
      }
      Supply::ExternalPower => {
        let Ok(next) = observe_external_power(&at, external, files);
        external = next;
      }
      Supply::Other => {}
    }
  }

  source_with_external(battery, external)
}

fn source_with_external(battery: Battery, external: ExternalPower) -> Result<PowerSource, Never> {
  Ok(match (battery, external) {
    (Battery::None, _) => PowerSource::WithoutBattery,
    (Battery::Present | Battery::OnCable, ExternalPower::Online)
    | (Battery::OnCable, ExternalPower::Unknown) => PowerSource::PluggedIn,
    (Battery::Present | Battery::OnCable, ExternalPower::Offline)
    | (Battery::Present, ExternalPower::Unknown) => PowerSource::OnBattery,
  })
}

fn observe_battery(
  at: &Path,
  previous: Battery,
  files: &mut impl FileSystem,
) -> Result<Battery, Never> {
  let Ok(reading) = reading(at, Attribute::Status, files);
  let Ok(status) = reading.text();

  Ok(match (status.as_deref(), previous) {
    (Some(CHARGING | FULL | "Not charging"), _) => Battery::OnCable,
    (Some(_) | None, Battery::None) => Battery::Present,
    (Some(_) | None, known) => known,
  })
}

fn observe_external_power(
  at: &Path,
  previous: ExternalPower,
  files: &mut impl FileSystem,
) -> Result<ExternalPower, Never> {
  let Ok(online) = reading(at, Attribute::Online, files);
  let reported = match online {
    Reading::Value(reported) => reported.parse::<u8>(),
    Reading::Absent | Reading::Invalid => return Ok(previous),
  };

  Ok(match (reported, previous) {
    (Ok(1..), _) | (Ok(0), ExternalPower::Online) => ExternalPower::Online,
    (Ok(0), ExternalPower::Unknown | ExternalPower::Offline) => ExternalPower::Offline,
    (Err(_not_an_online_value), known) => known,
  })
}

enum SystemSupply {
  System,
  Peripheral,
}

fn system_supply(at: &Path, files: &mut impl FileSystem) -> Result<SystemSupply, Never> {
  let Ok(reading) = reading(at, Attribute::Scope, files);
  let Ok(scope) = reading.text();

  Ok(match scope.as_deref() {
    Some("Device") => SystemSupply::Peripheral,
    Some(_) | None => SystemSupply::System,
  })
}

enum Presence {
  Present,
  Absent,
}

fn present(at: &Path, files: &mut impl FileSystem) -> Result<Presence, Never> {
  let Ok(reading) = reading(at, Attribute::Present, files);
  let Ok(present) = reading.text();

  Ok(match present.as_deref() {
    Some("0") => Presence::Absent,
    Some(_) | None => Presence::Present,
  })
}

enum Attribute {
  Type,
  Scope,
  Present,
  Status,
  Online,
}

enum Reading {
  Value(String),
  Absent,
  Invalid,
}

impl Reading {
  fn text(self) -> Result<Option<String>, Never> {
    Ok(match self {
      Self::Value(text) => Some(text),
      Self::Absent | Self::Invalid => None,
    })
  }
}

fn reading(at: &Path, which: Attribute, files: &mut impl FileSystem) -> Result<Reading, Never> {
  let Ok(path) = reading_path(at, which);

  Ok(match filesystem::read_text(path).run(files) {
    Ok(text) => Reading::Value(text.trim().to_owned()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Reading::Absent,
      Ordering::Less | Ordering::Greater => Reading::Invalid,
    },
  })
}

fn reading_path(at: &Path, which: Attribute) -> Result<PathBuf, Never> {
  Ok(match which {
    Attribute::Type => at.join("type"),
    Attribute::Scope => at.join("scope"),
    Attribute::Present => at.join("present"),
    Attribute::Status => at.join("status"),
    Attribute::Online => at.join("online"),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;

  fn add_wireless_mouse(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let peripheral = root.join("mouse");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&peripheral),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &peripheral.join("type"),
      b"Battery\n",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &peripheral.join("scope"),
      b"Device\n",
    ))?;

    Ok(())
  }

  #[test]
  fn only_present_system_batteries_enable_power_profiles()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("console-power-source"),
    )?;
    let read_source = || LocalFiles::run(source_at(&root));
    let battery = prepare_battery(&root)?;
    assert_eq!(read_source(), Ok(PowerSource::WithoutBattery));

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("present"),
      b"1\n",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("status"),
      b"Discharging\n",
    ))?;
    assert_eq!(read_source(), Ok(PowerSource::OnBattery));

    let dock = root.join("dock");
    check_battery(&battery, &dock)?;
    assert_eq!(read_source(), Ok(PowerSource::PluggedIn));

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &dock.join("online"),
      b"0\n",
    ))?;
    assert_eq!(read_source(), Ok(PowerSource::OnBattery));

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &dock.join("online"),
      b"unknown\n",
    ))?;
    assert_eq!(read_source(), Ok(PowerSource::PluggedIn));

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("status"),
      b"Discharging\n",
    ))?;
    assert_eq!(read_source(), Ok(PowerSource::OnBattery));
    Ok(())
  }

  #[cfg(test)]
  fn prepare_battery(root: &PathBuf) -> Result<PathBuf, Box<dyn std::error::Error>> {
    add_wireless_mouse(root)?;

    let battery = root.join("platform-battery");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&battery),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("type"),
      b"Battery\n",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("present"),
      b"0\n",
    ))?;
    Ok(battery)
  }

  #[cfg(test)]
  fn check_battery(battery: &PathBuf, dock: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(dock),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &dock.join("type"),
      b"USB_PD\n",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &dock.join("online"),
      b"1\n",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("status"),
      b"Not charging\n",
    ))?;
    Ok(())
  }

  #[test]
  fn battery_readings_use_the_present_system_battery() -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("console-battery-reading"),
    )?;
    let mouse = root.join("BAT0");
    let empty_bay = root.join("BAT1");
    let battery = root.join("platform-battery");

    for (supply, capacity) in [
      (&mouse, b"13\n"),
      (&empty_bay, b"20\n"),
      (&battery, b"62\n"),
    ] {
      add_discharging_battery(supply, capacity)?;
    }

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &mouse.join("scope"),
      b"Device\n",
    ))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &empty_bay.join("present"),
      b"0\n",
    ))?;

    assert_eq!(
      system_batteries_at(&root, &mut LocalFiles),
      Ok(vec![battery.clone()])
    );
    assert_eq!(
      crate::charge_at(&root, &mut LocalFiles),
      Ok(console_core_battery::Charge {
        percent: Some(62),
        filling: console_core_battery::Filling::No,
      })
    );

    check_adapter(root, &battery)
  }

  #[cfg(test)]
  fn check_adapter(root: PathBuf, battery: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
      crate::mains_at(&root, &mut LocalFiles),
      Ok(crate::Mains::NothingToAsk)
    );
    let adapter = root.join("ac");
    LocalFiles::run(filesystem::create_directory(&adapter))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &adapter.join("type"),
      b"Mains\n",
    ))?;

    for (reading, expected) in [(b"0\n", crate::Mains::Off), (b"1\n", crate::Mains::On)] {
      LocalFiles::run(console_operating_system_atomic_writes::whole(
        &adapter.join("online"),
        reading,
      ))?;
      assert_eq!(crate::mains_at(&root, &mut LocalFiles), Ok(expected));
    }

    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("status"),
      b"Not charging\n",
    ))?;
    assert_eq!(
      crate::charge_at(&root, &mut LocalFiles),
      Ok(console_core_battery::Charge {
        percent: Some(62),
        filling: console_core_battery::Filling::Charged,
      })
    );

    LocalFiles::run(filesystem::remove_folder_tree(root))?;

    Ok(())
  }

  fn add_discharging_battery(
    supply: &Path,
    capacity: &[u8],
  ) -> Result<(), Box<dyn std::error::Error>> {
    LocalFiles::run(filesystem::create_directory(supply))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &supply.join("type"),
      b"Battery\n",
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &supply.join("capacity"),
      capacity,
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &supply.join("status"),
      b"Discharging\n",
    ))?;

    Ok(())
  }
}
