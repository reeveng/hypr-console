//! One bounded pass over Linux's read-only hardware telemetry. Alarm bits
//! can clear on read, so only temperatures, limits and totals belong here.

use super::{AMDGPU, SENSORS, kernel_count, kernel_device, kernel_word};
use console_operating_system_atomic_writes::{LocalFiles, filesystem, read_bounded_text};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_resource_usage::hardware::{Component, Counters, Hardware, Millidegrees, Thermal};
use std::path::Path;

pub(super) const SENSOR_LIMIT: u32 = 64;
const REPORT_BYTES: u32 = 4096;
const MEMORY_CONTROLLER: &str = "/sys/devices/system/edac/mc/mc0";
const STORAGE_LINK: &str = "/sys/class/nvme/nvme0/device";

pub(super) fn observe() -> Result<Hardware, Never> {
  let Ok(memory_errors) = memory_errors();
  let Ok(storage_link) = storage_link();
  let mut hardware = Hardware {
    memory_errors,
    storage_link,
    ..Hardware::default()
  };
  let sensors = match LocalFiles::run(filesystem::read_directory(SENSORS)) {
    Ok(entries) => entries,
    Err(_unavailable) => return Ok(hardware),
  };

  let Ok(limit) = index(SENSOR_LIMIT);

  for entry in sensors.take(limit) {
    let sensor = match entry {
      Ok(sensor) => sensor,
      Err(_removed) => continue,
    };
    let Ok(resolved) = kernel_device(&sensor.path());
    let device = match resolved {
      Some(path) => path,
      None => continue,
    };
    let Ok(name) = kernel_word(&device.join("name"));
    let component = match name.as_deref() {
      Some("k10temp" | "coretemp") => Component::Processor,
      Some(AMDGPU | "nouveau" | "i915" | "xe") => Component::Graphics,
      Some("spd5118") => Component::Memory,
      Some("nvme") => Component::Storage,
      Some(_) | None => continue,
    };
    let Ok(sample) = temperature(&device, &mut LocalFiles);

    match sample {
      Some(thermal) => {
        let Ok(()) = hardware.observe(component, thermal);
      }
      None => continue,
    }
  }

  Ok(hardware)
}

pub(super) enum Power {
  Available,
  Unavailable,
}

pub(super) fn awake(device: &Path) -> Result<Power, Never> {
  power(device, &mut LocalFiles)
}

trait Attributes {
  fn word(&mut self, at: &Path) -> Result<Option<String>, Never>;
}

impl Attributes for LocalFiles {
  fn word(&mut self, at: &Path) -> Result<Option<String>, Never> {
    let Ok(path) = kernel_device(at);

    match path {
      Some(resolved) => kernel_word(&resolved),
      None => Ok(None),
    }
  }
}

#[doc = "NVMe exposes runtime power management on its parent PCI function."]
#[doc = "This advisory check never requests a resume or pins a power state."]
fn power(device: &Path, attributes: &mut impl Attributes) -> Result<Power, Never> {
  let Ok(status) = attributes.word(&device.join("device/power/runtime_status"));

  match status.as_deref() {
    Some("active") => Ok(Power::Available),
    Some("unsupported") => {
      let Ok(parent) = attributes.word(&device.join("device/device/power/runtime_status"));
      Ok(match parent.as_deref() {
        Some("active" | "unsupported") | None => Power::Available,
        Some(_) => Power::Unavailable,
      })
    }
    Some(_) | None => Ok(Power::Unavailable),
  }
}

fn temperature(
  device: &Path,
  attributes: &mut impl Attributes,
) -> Result<Option<Thermal>, Never> {
  let Ok(state) = power(device, attributes);

  match state {
    Power::Unavailable => return Ok(None),
    Power::Available => {}
  }

  let Ok(input) = attributes.word(&device.join("temp1_input"));
  let Ok(measured) = degrees(input);
  let current = match measured {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(maximum) = attributes.word(&device.join("temp1_max"));
  let Ok(high) = degrees(maximum);
  let Ok(limit) = attributes.word(&device.join("temp1_crit"));
  let Ok(critical) = degrees(limit);

  Ok(Some(Thermal {
    current,
    high,
    critical,
  }))
}

fn degrees(word: Option<String>) -> Result<Option<Millidegrees>, Never> {
  Ok(match word.map(|text| text.parse::<i32>()) {
    Some(Ok(value)) => Some(Millidegrees(value)),
    Some(Err(_invalid_temperature)) => None,
    None => None,
  })
}

fn memory_errors() -> Result<Option<Counters>, Never> {
  let Ok(controller) = kernel_device(Path::new(MEMORY_CONTROLLER));
  let device = match controller {
    Some(path) => path,
    None => return Ok(None),
  };
  let Ok(corrected) = kernel_count(&device.join("ce_count"));
  let Ok(uncorrected) = kernel_count(&device.join("ue_count"));
  observed(Counters {
    corrected,
    uncorrected,
    fatal: None,
  })
}

fn storage_link() -> Result<Option<Counters>, Never> {
  let Ok(link) = kernel_device(Path::new(STORAGE_LINK));
  let device = match link {
    Some(path) => path,
    None => return Ok(None),
  };
  let Ok(corrected) = report(&device.join("aer_dev_correctable"), "TOTAL_ERR_COR ");
  let Ok(uncorrected) = report(&device.join("aer_dev_nonfatal"), "TOTAL_ERR_NONFATAL ");
  let Ok(fatal) = report(&device.join("aer_dev_fatal"), "TOTAL_ERR_FATAL ");
  observed(Counters {
    corrected,
    uncorrected,
    fatal,
  })
}

fn observed(counters: Counters) -> Result<Option<Counters>, Never> {
  Ok(
    match (counters.corrected, counters.uncorrected, counters.fatal) {
      (None, None, None) => None,
      _ => Some(counters),
    },
  )
}

fn report(at: &Path, label: &str) -> Result<Option<u64>, Never> {
  match LocalFiles::run(read_bounded_text(at, REPORT_BYTES)) {
    Ok(text) => total(text.lines(), label),
    Err(_unavailable) => Ok(None),
  }
}

#[doc = "Individual error classes can overlap. Use exactly one kernel-supplied total."]
fn total(lines: std::str::Lines<'_>, label: &str) -> Result<Option<u64>, Never> {
  let mut matches = lines.flat_map(|line| line.strip_prefix(label));
  let field = match (matches.next(), matches.next()) {
    (Some(field), None) => field,
    _ => return Ok(None),
  };

  Ok(match field.trim().parse::<u64>() {
    Ok(count) => Some(count),
    Err(_invalid_total) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::PathBuf;

  #[derive(Default)]
  struct Sensors {
    reads: Vec<PathBuf>,
  }

  impl Attributes for Sensors {
    fn word(&mut self, at: &Path) -> Result<Option<String>, Never> {
      self.reads.push(at.to_owned());
      let value = match at.to_str() {
        Some("hwmon4/device/power/runtime_status") => "unsupported",
        Some("hwmon4/device/device/power/runtime_status") => "suspended",
        Some("hwmon8/device/power/runtime_status") => "active",
        Some("hwmon8/temp1_input") => "-250",
        Some("hwmon8/temp1_max") => "unknown",
        Some("hwmon8/temp1_crit") => "88000",
        Some(_) | None => return Ok(None),
      };
      Ok(Some(value.to_owned()))
    }
  }

  #[test]
  fn a_sleeping_controller_is_left_alone_even_when_only_its_parent_reports_power() {
    let mut sensors = Sensors::default();
    let Ok(sample) = temperature(Path::new("hwmon4"), &mut sensors);

    assert_eq!(sample, None);
    assert_eq!(
      sensors.reads,
      [
        Path::new("hwmon4/device/power/runtime_status"),
        Path::new("hwmon4/device/device/power/runtime_status"),
      ]
    );
  }

  #[test]
  fn a_signed_temperature_survives_an_unreadable_limit_without_reading_alarms() {
    let mut sensors = Sensors::default();
    let Ok(sample) = temperature(Path::new("hwmon8"), &mut sensors);

    assert_eq!(
      sensors.reads,
      [
        Path::new("hwmon8/device/power/runtime_status"),
        Path::new("hwmon8/temp1_input"),
        Path::new("hwmon8/temp1_max"),
        Path::new("hwmon8/temp1_crit"),
      ]
    );
    assert_eq!(
      sample,
      Some(Thermal {
        current: Millidegrees(-250),
        high: None,
        critical: Some(Millidegrees(88_000)),
      })
    );
  }

  #[test]
  fn an_unavailable_counter_is_distinct_from_an_observed_zero() {
    let Ok(absent) = observed(Counters::default());
    let partial = Counters {
      corrected: Some(0),
      ..Counters::default()
    };
    let Ok(present) = observed(partial);

    assert_eq!(absent, None);
    assert_eq!(present, Some(partial));
  }

  #[test]
  fn a_link_error_report_must_have_one_unambiguous_total_of_the_requested_kind() {
    for (text, expected) in [
      ("RxErr 4\nBadTLP 3\nTOTAL_ERR_COR 5\n", Some(5)),
      ("TOTAL_ERR_COR 0", Some(0)),
      ("TOTAL_ERR_NONFATAL 7", None),
      ("TOTAL_ERR_COR 7\nTOTAL_ERR_COR 8", None),
      ("TOTAL_ERR_COR 4 5", None),
      ("TOTAL_ERR_COR -1", None),
      ("TOTAL_ERR_COR 18446744073709551616", None),
    ] {
      let Ok(value) = total(text.lines(), "TOTAL_ERR_COR ");
      assert_eq!(value, expected);
    }
  }
}
