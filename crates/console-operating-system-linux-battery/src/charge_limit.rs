//! Charge ceilings exposed by the battery driver in sysfs.

use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{
  LocalFiles,
  filesystem::{self, FileSystem},
};
use console_core_never::Never;

use crate::Effect;
use crate::power::{Supply, supply_at};

use console_core_battery::charge_limit::{self, percent};
use console_operating_system_battery::charge_limit::Limit;

const END: &str = "charge_control_end_threshold";

#[must_use = "this effect does nothing until it is run"]
pub(super) fn available_at<Files: FileSystem>(
  root: &Path,
) -> impl Effect<Vec<Limit>, Never, Files> {
  move |files: &mut Files| read_limits(root, files)
}

fn read_limits(root: &Path, files: &mut impl FileSystem) -> Result<Vec<Limit>, Never> {
  let entries = match filesystem::read_directory(root).run(files) {
    Ok(entries) => entries,
    Err(_supply_directory_unavailable) => return Ok(Vec::new()),
  };

  let mut limits = Vec::new();

  for supply in entries.flatten() {
    let battery = match supply.file_name().into_string() {
      Ok(battery) => battery,
      Err(_not_a_text_name) => continue,
    };
    let Ok(candidate) = threshold(&supply.path(), files);
    let attribute = match candidate {
      Some(attribute) => attribute,
      None => continue,
    };
    let value = match filesystem::read_text(&attribute.0).run(files) {
      Ok(value) => value,
      Err(_attribute_unavailable) => continue,
    };
    let Ok(parsed) = percent(&value);

    limits.extend(parsed.map(|percent| Limit { battery, percent }));
  }

  limits.sort_by(|left, right| left.battery.cmp(&right.battery));

  Ok(limits)
}

struct Threshold(PathBuf);

fn threshold(battery: &Path, files: &mut impl FileSystem) -> Result<Option<Threshold>, Never> {
  let path = battery.join(END);
  let candidate = match filesystem::metadata(&path).run(files) {
    Ok(file) => (matches!(
      (file.is_file(), file.permissions().readonly()),
      (true, false)
    ))
    .then_some(Threshold(path)),
    Err(_attribute_unavailable) => None,
  };
  let attribute = match candidate {
    Some(attribute) => attribute,
    None => return Ok(None),
  };
  let Ok(supply) = supply_at(battery, files);

  threshold_with_supply(attribute, supply)
}

fn threshold_with_supply(
  attribute: Threshold,
  supply: Supply,
) -> Result<Option<Threshold>, Never> {
  Ok(match supply {
    Supply::SystemBattery => Some(attribute),
    Supply::ExternalPower | Supply::Other => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn set_at<'a, Files: ThresholdFiles>(
  root: &'a Path,
  battery: &'a str,
  value: u8,
) -> impl Effect<(), io::Error, Files> {
  move |files: &mut Files| write_limit(root, battery, value, files)
}

fn write_limit(
  root: &Path,
  battery: &str,
  value: u8,
  files: &mut impl ThresholdFiles,
) -> io::Result<()> {
  let Ok(limit) = charge_limit::checked(value);
  let validated = limit.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidInput,
      "Charge limit must be from 1 to 100 percent",
    )
  })?;

  let supplies = filesystem::read_directory(root).run(files)?;
  let candidate = match supplies
    .flatten()
    .find(|supply| supply.file_name() == battery)
  {
    Some(supply) => {
      let Ok(attribute) = threshold(&supply.path(), files);

      attribute
    }
    None => None,
  };
  let Threshold(path) = candidate.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::NotFound,
      "This battery has no adjustable charge limit",
    )
  })?;

  files.write_threshold(&path, validated)
}

pub(super) trait ThresholdFiles: FileSystem {
  fn write_threshold(&mut self, path: &Path, value: u8) -> io::Result<()>;
}

impl ThresholdFiles for LocalFiles {
  fn write_threshold(&mut self, path: &Path, value: u8) -> io::Result<()> {
    let mut attribute = filesystem::open_kernel_attribute(path).run(self)?;
    let contents = format!("{value}\n");
    io::Write::write_all(&mut attribute, contents.as_bytes())
  }
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::MetadataExt;

  use super::*;

  #[test]
  fn reads_and_sets_only_a_supported_system_battery() -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("console-charge-limit"),
    )?;
    let battery = root.join("BAT1");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&battery),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("type"),
      b"Battery\n",
    ))?;
    let Ok(limits) = LocalFiles::run(available_at(&root));
    assert!(limits.is_empty());

    let attribute = battery.join(END);
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &attribute, b"100\n",
    ))?;
    check_attribute(root, &battery, &attribute)
  }

  #[cfg(test)]
  fn check_attribute(
    root: PathBuf,
    battery: &PathBuf,
    attribute: &PathBuf,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let before = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(attribute),
    )?;
    LocalFiles::run(set_at(&root, "BAT1", 83))?;
    let after = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(attribute),
    )?;
    assert_eq!(before.ino(), after.ino());
    assert_eq!(
      LocalFiles::run(available_at(&root)),
      Ok(vec![Limit {
        battery: "BAT1".to_owned(),
        percent: 83
      }])
    );
    assert!(
      matches!(LocalFiles::run(set_at(&root, "../BAT1", 90)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );
    assert!(
      matches!(LocalFiles::run(set_at(&root, "BAT1", 0)), Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    );
    let to_string = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(battery.join(END)),
    )?;
    assert_eq!(to_string, "83\n");

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &battery.join("scope"),
      b"Device\n",
    ))?;
    let Ok(peripheral_limits) = LocalFiles::run(available_at(&root));
    assert!(peripheral_limits.is_empty());
    assert!(
      matches!(LocalFiles::run(set_at(&root, "BAT1", 90)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );
    Ok(())
  }
}
