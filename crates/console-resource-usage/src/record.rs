//! JSONL records have a one-mebibyte limit, excluding the line ending.
//! Older records can leave out optional readings. A malformed optional
//! number or amount remains absent, and a malformed line is skipped.

use alloc::string::String;
use alloc::vec::Vec;

use console_core_never::Never;
use console_core_number_conversion::fitted;
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use crate::{Moment, Power, Seconds, WattHours};

pub const MAX_RECORD_BYTES: u64 = 1_048_576;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoggedMoment {
  at: u64,
  #[serde(default)]
  up: OptionalNumber<f64>,
  #[serde(default)]
  slept: OptionalNumber<f64>,
  #[serde(default)]
  energy: OptionalNumber<f64>,
  #[serde(default)]
  draw: OptionalNumber<f64>,
  #[serde(default)]
  gpu: OptionalNumber<f64>,
  #[serde(default)]
  percent: OptionalNumber<i32>,
  #[serde(default)]
  power: OptionalNumber<Power>,
  #[serde(default)]
  hardware: OptionalNumber<crate::hardware::Hardware>,
  #[serde(default)]
  busy: LoggedAmounts,
  #[serde(default)]
  held: LoggedAmounts,
  #[serde(default)]
  restarts: LoggedAmounts,
  #[serde(default)]
  crashes: LoggedAmounts,
}

#[derive(Default)]
struct OptionalNumber<T>(Option<T>);

impl<'de, T: DeserializeOwned> Deserialize<'de> for OptionalNumber<T> {
  fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    let value = Value::deserialize(decoder)?;

    Ok(Self(match serde_json::from_value(value) {
      Ok(number) => Some(number),
      Err(_not_the_recorded_number_type) => None,
    }))
  }
}

#[derive(Default)]
struct LoggedAmounts(Vec<(String, f64)>);

impl<'de> Deserialize<'de> for LoggedAmounts {
  fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    let value = Value::deserialize(decoder)?;

    Ok(Self(match value {
      Value::Object(values) => values
        .into_iter()
        .flat_map(|(name, amount)| amount.as_f64().map(|number| (name, number)))
        .collect(),
      Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
        Vec::new()
      }
    }))
  }
}

pub fn of(text: &str) -> Result<Option<Moment>, Never> {
  let Ok(bytes) = fitted::<_, u64>(text.len());

  match bytes {
    ..=MAX_RECORD_BYTES => {}
    _ => return Ok(None),
  }

  Ok(match serde_json::from_str::<LoggedMoment>(text) {
    Ok(logged) => Some(Moment::from(logged)),
    Err(_unreadable) => None,
  })
}

impl From<LoggedMoment> for Moment {
  fn from(logged: LoggedMoment) -> Self {
    Self {
      at: logged.at,
      up: logged.up.0.map(Seconds),
      slept: Seconds(match logged.slept.0 {
        Some(seconds) => seconds,
        None => 0.0,
      }),
      energy: logged.energy.0.map(WattHours),
      draw: logged.draw.0,
      gpu: logged.gpu.0,
      percent: logged.percent.0,
      power: match logged.power.0 {
        Some(recorded) => recorded,
        None => Power::default(),
      },
      hardware: logged.hardware.0,
      busy: logged.busy.0,
      held: logged.held.0,
      restarts: logged.restarts.0,
      crashes: logged.crashes.0,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::boxed::Box;
  use alloc::string::ToString;

  #[test]
  fn older_records_keep_valid_readings_and_omit_unavailable_values()
  -> Result<(), Box<dyn core::error::Error>> {
    let Ok(parsed) = of(r#"{"at":7,"up":32.4,"draw":"unknown","busy":{"a":3.2,"b":"unknown"}}"#);
    let logged = parsed.ok_or("the old record should still be readable")?;

    assert_eq!(logged.at, 7);
    assert_eq!(logged.hardware, None);
    assert_eq!(logged.up, Some(Seconds(32.4)));
    assert_eq!(logged.slept, Seconds(0.0));
    assert_eq!(logged.draw, None);
    assert_eq!(logged.busy, [("a".to_string(), 3.2)]);
    assert!(logged.held.is_empty());

    Ok(())
  }

  #[test]
  fn a_malformed_sensor_does_not_discard_the_rest_of_the_record()
  -> Result<(), Box<dyn core::error::Error>> {
    let Ok(parsed) = of(r#"{"at":8,"hardware":{"memory":{"current":"garbled"}},"energy":14.1}"#);
    let logged = parsed.ok_or("missing record")?;
    assert_eq!(logged.hardware, None);
    assert_eq!(logged.energy, Some(WattHours(14.1)));
    Ok(())
  }

  #[test]
  fn a_sensor_snapshot_survives_a_log_round_trip() -> Result<(), Box<dyn core::error::Error>> {
    let Ok(parsed) =
      of(r#"{"at":9,"hardware":{"memory":{"current":55000,"high":55000,"critical":85000}}}"#);
    let logged = parsed.ok_or("missing snapshot")?;
    let thermal = logged
      .hardware
      .and_then(|sample| sample.memory)
      .ok_or("missing thermal reading")?;
    assert_eq!(thermal.current.0, 55000);
    let encoded = crate::serialize(&logged)?;
    let Ok(restored) = of(&encoded);
    assert_eq!(restored, Some(logged));
    Ok(())
  }
}
