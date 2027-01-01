//! One sampling interval of hardware observations. A sensor owns its limits.
//! Missing telemetry stays absent, including across counter resets.

use console_core_never::Never;
use core::cmp::Ordering;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent, deny_unknown_fields)]
pub struct Millidegrees(pub i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thermal {
  pub current: Millidegrees,
  pub high: Option<Millidegrees>,
  pub critical: Option<Millidegrees>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
  Unknown,
  Below,
  High,
  Critical,
}

impl Thermal {
  #[doc = "Only limits reported by this sensor count. Reaching a limit includes equality."]
  pub fn level(self) -> Result<Level, Never> {
    let high = self.high.map(|limit| self.current.cmp(&limit));
    let critical = self.critical.map(|limit| self.current.cmp(&limit));

    Ok(match (critical, high) {
      (Some(Ordering::Equal | Ordering::Greater), _) => Level::Critical,
      (_, Some(Ordering::Equal | Ordering::Greater)) => Level::High,
      (None, None) => Level::Unknown,
      (Some(Ordering::Less), _) | (_, Some(Ordering::Less)) => Level::Below,
    })
  }

  fn priority(self) -> Result<(Level, Millidegrees), Never> {
    let Ok(level) = self.level();
    Ok((level, self.current))
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Counters {
  pub corrected: Option<u64>,
  pub uncorrected: Option<u64>,
  pub fatal: Option<u64>,
}

impl Counters {
  #[doc = "Each series needs two readings in nondecreasing order to have a known delta."]
  pub fn increase(self, previous: Self) -> Result<Self, Never> {
    let delta = |(now, then): (u64, u64)| now.checked_sub(then);

    Ok(Self {
      corrected: self.corrected.zip(previous.corrected).and_then(delta),
      uncorrected: self.uncorrected.zip(previous.uncorrected).and_then(delta),
      fatal: self.fatal.zip(previous.fatal).and_then(delta),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
  Processor,
  Graphics,
  Memory,
  Storage,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hardware {
  pub processor: Option<Thermal>,
  pub graphics: Option<Thermal>,
  pub memory: Option<Thermal>,
  pub storage: Option<Thermal>,
  pub memory_errors: Option<Counters>,
  pub storage_link: Option<Counters>,
}

impl Hardware {
  #[doc = "Keep the most severe sensor, then the hottest. Never mix limits across sensors."]
  pub fn observe(&mut self, component: Component, reading: Thermal) -> Result<(), Never> {
    let slot = match component {
      Component::Processor => &mut self.processor,
      Component::Graphics => &mut self.graphics,
      Component::Memory => &mut self.memory,
      Component::Storage => &mut self.storage,
    };

    let selected = match *slot {
      None => reading,
      Some(earlier) => {
        let Ok(current) = reading.priority();
        let Ok(previous) = earlier.priority();

        match current.cmp(&previous) {
          Ordering::Greater => reading,
          Ordering::Less | Ordering::Equal => earlier,
        }
      }
    };

    *slot = Some(selected);
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const UNRATED: Thermal = Thermal {
    current: Millidegrees(98_000),
    high: None,
    critical: None,
  };
  const HIGH: Thermal = Thermal {
    current: Millidegrees(64_000),
    high: Some(Millidegrees(64_000)),
    critical: None,
  };
  const CRITICAL: Thermal = Thermal {
    current: Millidegrees(56_000),
    high: None,
    critical: Some(Millidegrees(56_000)),
  };

  #[test]
  fn levels_use_reported_limits_including_the_boundary() {
    let below = Thermal {
      current: Millidegrees(i32::MIN),
      ..HIGH
    };
    let both = Thermal {
      critical: HIGH.high,
      ..HIGH
    };
    assert_eq!(UNRATED.level(), Ok(Level::Unknown));
    assert_eq!(below.level(), Ok(Level::Below));
    assert_eq!(HIGH.level(), Ok(Level::High));
    assert_eq!(CRITICAL.level(), Ok(Level::Critical));
    assert_eq!(both.level(), Ok(Level::Critical));
  }

  #[test]
  fn a_hotter_sensor_cannot_displace_a_more_severe_reading() {
    let mut sample = Hardware::default();
    let hotter = Thermal {
      current: Millidegrees(70_000),
      ..HIGH
    };

    for reading in [UNRATED, HIGH, hotter, HIGH, UNRATED] {
      let Ok(()) = sample.observe(Component::Memory, reading);
    }

    assert_eq!(sample.memory, Some(hotter));
    let Ok(()) = sample.observe(Component::Memory, CRITICAL);
    let Ok(()) = sample.observe(Component::Memory, hotter);
    let Ok(()) = sample.observe(Component::Graphics, UNRATED);
    assert_eq!(sample.memory, Some(CRITICAL));
    assert_eq!(sample.graphics, Some(UNRATED));
    assert_eq!(sample.processor, None);
    assert_eq!(sample.storage, None);
  }

  #[test]
  fn a_reset_affects_only_its_own_series_and_known_zero_is_preserved() {
    let previous = Counters {
      corrected: Some(u64::MAX),
      uncorrected: Some(0),
      fatal: Some(7),
    };
    let current = Counters {
      corrected: Some(0),
      uncorrected: Some(u64::MAX),
      fatal: Some(7),
    };
    let Ok(delta) = current.increase(previous);
    assert_eq!(delta.corrected, None);
    assert_eq!(delta.uncorrected, Some(u64::MAX));
    assert_eq!(delta.fatal, Some(0));
    let missing = Counters::default();
    assert_eq!(missing.increase(previous), Ok(missing));
    assert_eq!(current.increase(missing), Ok(missing));
  }

  #[test]
  fn an_unrepresentable_counter_or_misspelled_field_cannot_become_a_reading() {
    for input in [
      r#"{"memory_errors":{"corrected":18446744073709551616}}"#,
      r#"{"memory_errors":{"fatal":-1}}"#,
      r#"{"storage_link":{"correctable":0}}"#,
      r#"{"memory":{"current":42000,"crit":41000}}"#,
      r#"{"ram":{"current":42000}}"#,
    ] {
      let error = serde_json::from_str::<Hardware>(input).expect_err("invalid hardware field");
      assert_eq!(error.classify(), serde_json::error::Category::Data);
    }
  }

  #[test]
  fn partial_samples_round_trip_without_inventing_a_limit() -> Result<(), serde_json::Error> {
    let input = r#"{"memory":{"current":-500},"storage_link":{"corrected":0}}"#;
    let sample: Hardware = serde_json::from_str(input)?;
    let memory = Thermal {
      current: Millidegrees(-500),
      ..UNRATED
    };
    assert_eq!(sample.memory, Some(memory));
    assert_eq!(sample.storage_link.and_then(|counts| counts.fatal), None);
    assert_eq!(
      sample.storage_link.and_then(|counts| counts.corrected),
      Some(0)
    );
    let bytes = serde_json::to_vec(&sample)?;
    let output: Hardware = serde_json::from_slice(&bytes)?;
    assert_eq!(sample, output);
    Ok(())
  }
}

#[cfg(kani)]
#[path = "../proofs/hardware.rs"]
mod proofs;
