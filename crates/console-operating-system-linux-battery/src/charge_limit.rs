//! Charge ceilings exposed by the battery driver in sysfs.

use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use crate::power::{Supply, supply_at};
use crate::{Effect, Service};

pub use console_battery::charge_limit::{COMMAND, Limit, percent};

const END: &str = "charge_control_end_threshold";

#[must_use]
pub fn available<ServiceProvider: Service>() -> impl Effect<Vec<Limit>, Never, ServiceProvider> {
  ServiceProvider::adjustable_limits
}

pub(super) fn available_at(root: &Path) -> Result<Vec<Limit>, Never> {
  let entries = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(root),
  ) {
    Ok(entries) => entries,
    Err(_supply_directory_unavailable) => return Ok(Vec::new()),
  };

  let mut limits: Vec<Limit> = entries
    .flatten()
    .filter_map(|supply| {
      let at = supply.path();
      let name = supply.file_name().into_string();
      let battery = match name {
        Ok(battery) => battery,
        Err(_not_a_text_name) => return None,
      };
      let Ok(candidate) = threshold(&at);
      let attribute = candidate?;
      let reported = console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_text(&attribute.0),
      );
      let value = match reported {
        Ok(value) => value,
        Err(_attribute_unavailable) => return None,
      };
      let Ok(parsed) = percent(&value);
      let percent = parsed?;
      Some(Limit { battery, percent })
    })
    .collect();
  limits.sort_by(|left, right| left.battery.cmp(&right.battery));
  Ok(limits)
}

struct Threshold(PathBuf);

fn threshold(battery: &Path) -> Result<Option<Threshold>, Never> {
  let path = battery.join(END);
  let supported = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata(&path),
  )
  .is_ok_and(|file| file.is_file() && !file.permissions().readonly());

  match bool::then_some(supported, ()) {
    Some(()) => {}
    None => return Ok(None),
  }

  let Ok(supply) = supply_at(battery);

  Ok(match supply {
    Supply::SystemBattery => Some(Threshold(path)),
    Supply::ExternalPower | Supply::Other => None,
  })
}

#[must_use]
pub fn set<ServiceProvider: Service>(
  battery: &str,
  value: u8,
) -> impl Effect<(), io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.set_limit(battery, value)
}

pub(super) fn set_at(root: &Path, battery: &str, value: u8) -> io::Result<()> {
  match { ::core::primitive::bool::then_some(!(1..=100).contains(&value), ()) } {
    ::core::option::Option::Some(()) => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "Charge limit must be from 1 to 100 percent",
      ));
    }
    ::core::option::Option::None => {}
  }

  let supplies = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(root),
  )?;
  let attribute = supplies
    .flatten()
    .find(|supply| supply.file_name() == battery)
    .and_then(|supply| {
      let Ok(candidate) = threshold(&supply.path());
      candidate
    })
    .ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::NotFound,
        "This battery has no adjustable charge limit",
      )
    })?;

  write_threshold(attribute, value)
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  expect(
    explicit040_no_torn_write,
    reason = "the sysfs charge-threshold inode delivers writes to the driver; renaming a file over it cannot set the attribute"
  )
)]
fn write_threshold(Threshold(path): Threshold, value: u8) -> io::Result<()> {
  std::fs::write(path, format!("{value}\n"))
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::MetadataExt;

  use super::*;

  #[test]
  fn reads_and_sets_only_a_supported_system_battery() -> Result<(), Box<dyn std::error::Error>> {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("console-charge-limit"),
    )?;
    let battery = root.join("BAT1");
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&battery),
    )?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &battery.join("type"),
      b"Battery\n",
    ))?;
    let Ok(limits) = available_at(&root);
    assert!(limits.is_empty());

    let attribute = battery.join(END);
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &attribute, b"100\n",
    ))?;
    let before = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::metadata(&attribute),
    )?;
    set_at(&root, "BAT1", 83)?;
    let after = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::metadata(&attribute),
    )?;
    assert_eq!(before.ino(), after.ino());
    assert_eq!(
      available_at(&root),
      Ok(vec![Limit {
        battery: "BAT1".to_owned(),
        percent: 83
      }])
    );
    assert!(
      matches!(set_at(&root, "../BAT1", 90), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );
    assert!(
      matches!(set_at(&root, "BAT1", 0), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    let to_string = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(battery.join(END)),
    )?;
    assert_eq!(to_string, "83\n");

    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &battery.join("scope"),
      b"Device\n",
    ))?;
    let Ok(peripheral_limits) = available_at(&root);
    assert!(peripheral_limits.is_empty());
    assert!(
      matches!(set_at(&root, "BAT1", 90), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );
    Ok(())
  }
}
