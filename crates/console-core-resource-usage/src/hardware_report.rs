//! Summarize recorded observations without inferring the condition of a device.
//! Missing hardware samples break the chain of adjacent counter readings.

use crate::hardware::{Counters, Hardware, Level, Millidegrees, Thermal};
use crate::{Moment, WattHours, elapsed};
use alloc::format;
use alloc::string::String;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use core::cmp::Ordering;
use core::fmt::{self, Display, Formatter};

#[derive(Default)]
struct Count(Option<u128>);

impl Count {
  fn record(&mut self, value: Option<u64>) -> Result<(), Never> {
    match value {
      Some(increment) => {
        let total = self.0.get_or_insert(0);
        *total = total.within_limits_add(u128::from(increment));
      }
      None => {}
    }

    Ok(())
  }
}

impl Display for Count {
  fn fmt(&self, output: &mut Formatter<'_>) -> fmt::Result {
    match self.0 {
      Some(count) => count.fmt(output),
      None => output.write_str("unknown"),
    }
  }
}

#[derive(Default)]
struct Temperatures {
  readings: Option<(Thermal, Millidegrees)>,
  high: Count,
  critical: Count,
}

impl Temperatures {
  fn observe(&mut self, reading: Option<Thermal>) -> Result<(), Never> {
    let sensor = match reading {
      Some(sensor) => sensor,
      None => return Ok(()),
    };
    let peak = match self.readings {
      Some((_, previous)) => previous.max(sensor.current),
      None => sensor.current,
    };
    self.readings = Some((sensor, peak));
    let Ok(level) = sensor.level();
    let (high, critical) = match level {
      Level::Unknown => return Ok(()),
      Level::Below => (0, 0),
      Level::High => (1, 0),
      Level::Critical => (0, 1),
    };
    let Ok(()) = self.high.record(sensor.high.map(|_| high));
    self.critical.record(sensor.critical.map(|_| critical))
  }
}

struct Degrees(Option<Millidegrees>);

impl Display for Degrees {
  fn fmt(&self, output: &mut Formatter<'_>) -> fmt::Result {
    match self.0 {
      Some(Millidegrees(value)) => write!(output, "{} °C", f64::from(value) / 1000.0),
      None => output.write_str("unknown"),
    }
  }
}

impl Display for Temperatures {
  fn fmt(&self, output: &mut Formatter<'_>) -> fmt::Result {
    match self.readings {
      Some((latest, peak)) => write!(
        output,
        "latest {}, peak {}, high {}, critical {} (latest limits {} / {})",
        Degrees(Some(latest.current)),
        Degrees(Some(peak)),
        self.high,
        self.critical,
        Degrees(latest.high),
        Degrees(latest.critical),
      ),
      None => output.write_str("unknown"),
    }
  }
}

#[derive(Default)]
struct Errors {
  corrected: Count,
  uncorrected: Count,
  fatal: Count,
}

impl Errors {
  fn record(&mut self, counters: Option<Counters>) -> Result<(), Never> {
    let reading = match counters {
      Some(reading) => reading,
      None => return Ok(()),
    };
    let Ok(()) = self.corrected.record(reading.corrected);
    let Ok(()) = self.uncorrected.record(reading.uncorrected);
    self.fatal.record(reading.fatal)
  }

  fn compare(&mut self, pair: Option<(Counters, Counters)>) -> Result<(), Never> {
    match pair {
      Some((before, after)) => {
        let Ok(delta) = after.increase(before);
        self.record(Some(delta))
      }
      None => Ok(()),
    }
  }
}

fn interval(before: &Moment, after: &Moment) -> Result<Option<(Hardware, Hardware)>, Never> {
  let boot = before
    .power
    .boot
    .as_deref()
    .zip(after.power.boot.as_deref());

  match boot {
    Some(("", _)) | Some((_, "")) | None => return Ok(None),
    Some((first, second)) => match first.cmp(second) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Ok(None),
    },
  }

  let pair = before.hardware.zip(after.hardware);
  Ok(
    match before.power.monotonic_ns.zip(after.power.monotonic_ns) {
      Some((first, second)) => match first.cmp(&second) {
        Ordering::Less => pair,
        Ordering::Equal | Ordering::Greater => None,
      },
      None => {
        let Ok(duration) = elapsed(before, after);
        duration.and(pair)
      }
    },
  )
}

struct Capacity(Option<WattHours>);

impl Display for Capacity {
  fn fmt(&self, output: &mut Formatter<'_>) -> fmt::Result {
    match self.0 {
      Some(WattHours(value)) => write!(output, "{value:.2} Wh"),
      None => output.write_str("unknown"),
    }
  }
}

#[derive(Default)]
struct Battery {
  full: Option<WattHours>,
  design: Option<WattHours>,
}

impl Display for Battery {
  fn fmt(&self, output: &mut Formatter<'_>) -> fmt::Result {
    write!(
      output,
      "full {} / design {}",
      Capacity(self.full),
      Capacity(self.design)
    )?;

    match (self.full, self.design) {
      (
        Some(WattHours(full @ 0.0..=f64::MAX)),
        Some(WattHours(design @ f64::MIN_POSITIVE..=f64::MAX)),
      ) => match (full / design) * 100.0 {
        percent @ 0.0..=f64::MAX => write!(output, " ({percent:.1}% of design)"),
        _ => Ok(()),
      },
      _ => Ok(()),
    }
  }
}

#[doc = "Report the last available reading and peak for each sensor in log order."]
#[doc = "High and critical counts are disjoint. Only observed thresholds contribute."]
pub fn summarize_hardware(moments: &[Moment]) -> Result<String, Never> {
  let mut samples = 0_u64;
  let mut cpu = Temperatures::default();
  let mut gpu = Temperatures::default();
  let mut memory = Temperatures::default();
  let mut storage = Temperatures::default();
  let mut battery = Battery::default();

  for moment in moments {
    let hardware = match moment.hardware {
      Some(hardware) => hardware,
      None => continue,
    };
    samples = samples.within_limits_add(1);
    let Ok(()) = cpu.observe(hardware.processor);
    let Ok(()) = gpu.observe(hardware.graphics);
    let Ok(()) = memory.observe(hardware.memory);
    let Ok(()) = storage.observe(hardware.storage);

    match (moment.power.full, moment.power.design) {
      (None, None) => {}
      (full, design) => battery = Battery { full, design },
    }
  }

  let mut ram = Errors::default();
  let mut link = Errors::default();
  let heading = match samples {
    0 => {
      return Ok(String::from(
        "Hardware samples 0\nNo hardware readings recorded.\n",
      ));
    }
    1 => {
      for sample in moments.iter().flat_map(|moment| moment.hardware) {
        let Ok(()) = ram.record(sample.memory_errors);
        let Ok(()) = link.record(sample.storage_link);
      }

      "Latest error counter totals"
    }
    _ => {
      for [before, after] in moments.array_windows::<2>() {
        let Ok(observed) = interval(before, after);
        let (earlier, later) = match observed {
          Some(pair) => pair,
          None => continue,
        };
        let Ok(()) = ram.compare(earlier.memory_errors.zip(later.memory_errors));
        let Ok(()) = link.compare(earlier.storage_link.zip(later.storage_link));
      }

      "Observed error increases across adjacent samples on the same boot"
    }
  };

  Ok(format!(
    "Hardware samples {samples}\nCPU  {cpu}\nGPU  {gpu}\nMemory module  {memory}\nNVMe  {storage}\n\
     Battery capacity  {battery}\n{heading}\nMemory  corrected {}, uncorrected {}\n\
     NVMe PCIe  corrected {}, nonfatal {}, fatal {}\n",
    ram.corrected, ram.uncorrected, link.corrected, link.uncorrected, link.fatal,
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Power, Seconds};
  use alloc::vec::Vec;

  fn sample(hardware: Hardware, time: u64) -> Result<Moment, Never> {
    Ok(Moment {
      at: time,
      up: None,
      slept: Seconds(0.0),
      energy: None,
      draw: None,
      gpu: None,
      percent: None,
      power: Power {
        boot: Some(String::from("private-boot")),
        monotonic_ns: Some(time),
        ..Power::default()
      },
      hardware: Some(hardware),
      busy: Vec::new(),
      held: Vec::new(),
      restarts: Vec::new(),
      crashes: Vec::new(),
    })
  }

  const WARM: Thermal = Thermal {
    current: Millidegrees(70_000),
    high: Some(Millidegrees(70_000)),
    critical: Some(Millidegrees(84_000)),
  };

  const BASELINE: Counters = Counters {
    corrected: Some(20),
    uncorrected: Some(2),
    fatal: Some(0),
  };

  #[test]
  fn old_records_are_not_zero_readings() {
    let Ok(mut old) = sample(Hardware::default(), 1);
    old.hardware = None;
    old.power.full = Some(WattHours(99.0));
    let Ok(report) = summarize_hardware(&[old]);
    assert_eq!(
      report,
      "Hardware samples 0\nNo hardware readings recorded.\n"
    );
  }

  #[test]
  fn a_single_reading_reports_totals_without_identifiers_or_assumed_limits() {
    let hardware = Hardware {
      processor: Some(WARM),
      graphics: Some(Thermal {
        high: None,
        critical: None,
        ..WARM
      }),
      memory_errors: Some(Counters {
        fatal: None,
        ..BASELINE
      }),
      storage_link: Some(BASELINE),
      ..Hardware::default()
    };
    let Ok(mut first) = sample(hardware, 1);
    first.power.design = Some(WattHours(52.5));
    let Ok(report) = summarize_hardware(&[first]);
    assert_eq!(
      report,
      "Hardware samples 1\n\
      CPU  latest 70 °C, peak 70 °C, high 1, critical 0 (latest limits 70 °C / 84 °C)\n\
      GPU  latest 70 °C, peak 70 °C, high unknown, critical unknown (latest limits unknown / unknown)\n\
      Memory module  unknown\nNVMe  unknown\n\
      Battery capacity  full unknown / design 52.50 Wh\n\
      Latest error counter totals\n\
      Memory  corrected 20, uncorrected 2\n\
      NVMe PCIe  corrected 20, nonfatal 2, fatal 0\n"
    );
  }

  #[test]
  fn latest_available_values_survive_missing_samples_and_peak_uses_sensor_limits() {
    let hot = Thermal {
      current: Millidegrees(84_000),
      ..WARM
    };
    let Ok(mut first) = sample(
      Hardware {
        memory: Some(hot),
        storage: Some(WARM),
        ..Hardware::default()
      },
      1,
    );
    first.power.design = Some(WattHours(50.0));
    let Ok(mut second) = sample(
      Hardware {
        memory: Some(WARM),
        ..Hardware::default()
      },
      2,
    );
    second.power.full = Some(WattHours(41.25));
    let Ok(mut old) = sample(Hardware::default(), 3);
    old.hardware = None;
    old.power.full = Some(WattHours(1.0));
    let Ok(report) = summarize_hardware(&[first, second, old]);
    assert!(report.contains("Hardware samples 2"));
    assert!(report.contains("Memory module  latest 70 °C, peak 84 °C, high 1, critical 1"));
    assert!(report.contains("NVMe  latest 70 °C, peak 70 °C, high 1, critical 0"));
    assert!(report.contains("full 41.25 Wh / design unknown\n"));
  }

  #[test]
  fn battery_percentage_uses_a_single_reading_and_valid_design_capacity() {
    let Ok(mut moment) = sample(Hardware::default(), 1);
    moment.power.full = Some(WattHours(41.25));
    moment.power.design = Some(WattHours(50.0));
    let Ok(report) = summarize_hardware(core::slice::from_ref(&moment));
    assert!(report.contains("full 41.25 Wh / design 50.00 Wh (82.5% of design)"));

    moment.power.design = Some(WattHours(0.0));
    let Ok(invalid) = summarize_hardware(&[moment]);
    assert!(invalid.contains("full 41.25 Wh / design 0.00 Wh\n"));
  }

  #[test]
  fn a_temperature_just_below_a_limit_stays_distinguishable() {
    let hardware = Hardware {
      processor: Some(Thermal {
        current: Millidegrees(54_999),
        high: Some(Millidegrees(55_000)),
        critical: None,
      }),
      ..Hardware::default()
    };
    let Ok(moment) = sample(hardware, 1);
    let Ok(report) = summarize_hardware(&[moment]);
    assert!(report.contains(
      "latest 54.999 °C, peak 54.999 °C, high 0, critical unknown (latest limits 55 °C / unknown)"
    ));
  }

  #[test]
  fn increases_exclude_each_reset_independently_and_include_measured_zero() {
    let hardware = Hardware {
      memory_errors: Some(BASELINE),
      storage_link: Some(BASELINE),
      ..Hardware::default()
    };
    let Ok(first) = sample(hardware, 1);
    let Ok(next) = sample(
      Hardware {
        memory_errors: Some(Counters {
          corrected: Some(3),
          ..BASELINE
        }),
        storage_link: Some(Counters {
          corrected: Some(24),
          uncorrected: None,
          fatal: Some(1),
        }),
        ..hardware
      },
      2,
    );
    let Ok(report) = summarize_hardware(&[first, next]);
    assert!(report.contains("Observed error increases"));
    assert!(report.contains("Memory  corrected unknown, uncorrected 0"));
    assert!(report.contains("NVMe PCIe  corrected 4, nonfatal unknown, fatal 1"));
  }

  #[test]
  fn independent_intervals_add_without_counting_a_counter_restart() {
    let mut readings = Vec::new();

    for (time, corrected) in [(1, 25), (2, 29), (3, 1), (4, 3)] {
      let hardware = Hardware {
        memory_errors: Some(Counters {
          corrected: Some(corrected),
          ..Counters::default()
        }),
        ..Hardware::default()
      };
      let Ok(reading) = sample(hardware, time);
      readings.push(reading);
    }

    let Ok(report) = summarize_hardware(&readings);
    assert!(report.contains("Memory  corrected 6, uncorrected unknown"));
  }

  #[test]
  fn missing_samples_reboots_and_backwards_clocks_never_bridge_a_gap() {
    let hardware = Hardware {
      memory_errors: Some(BASELINE),
      ..Hardware::default()
    };
    let Ok(mut first) = sample(hardware, 10);
    first.up = Some(Seconds(1.0));
    let Ok(mut next) = sample(hardware, 20);
    next.up = Some(Seconds(2.0));
    let mut gap = first.clone();
    gap.hardware = None;
    let Ok(interrupted) = summarize_hardware(&[first.clone(), gap, next.clone()]);
    assert!(interrupted.contains("Memory  corrected unknown, uncorrected unknown"));

    for (boot, clock) in [
      (None, Some(20)),
      (Some("other"), Some(20)),
      (Some("private-boot"), Some(9)),
      (Some("private-boot"), Some(10)),
    ] {
      let mut later = next.clone();
      later.power.boot = boot.map(String::from);
      later.power.monotonic_ns = clock;
      let Ok(discontinuous) = summarize_hardware(&[first.clone(), later]);
      assert!(discontinuous.contains("Memory  corrected unknown, uncorrected unknown"));
    }

    next.power.monotonic_ns = None;
    let Ok(uptime) = summarize_hardware(&[first, next]);
    assert!(uptime.contains("Memory  corrected 0, uncorrected 0"));
  }
}
