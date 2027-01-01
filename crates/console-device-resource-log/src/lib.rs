//! Encode and decode bounded JSON Lines resource observations.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

use alloc::{
  format,
  string::{String, ToString},
};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_resource_usage::{Moment, Power, Sample, Seconds, WattHours, hardware};

mod record;
pub use record::{MAX_RECORD_BYTES, of};

const FRACTION: u32 = 1;

const WHOLE_NUMBER: u32 = 0;

fn json_string(text: &str) -> Result<String, Never> {
  Ok(serde_json::Value::String(text.to_string()).to_string())
}

pub type EncodingError = serde_json::Error;

pub fn serialize(moment: &Moment) -> Result<String, EncodingError> {
  let mut text = format!("{{\"at\":{}", moment.at);

  match moment.up {
    Some(Seconds(up)) => text.push_str(&format!(",\"up\":{up:.1}")),
    None => {}
  }

  let Seconds(slept) = moment.slept;
  text.push_str(&format!(",\"slept\":{slept:.1}"));

  let Ok(()) = serialize_energy(moment, &mut text);

  let encoded_power = serialize_encoded_power(moment, &mut text)?;

  match encoded_power {
    Some(power) => text.push_str(&format!(",\"power\":{power}")),
    None => {}
  }

  if let Some(reading) = &moment.hardware {
    let encoded = serde_json::to_string(reading)?;
    text.push_str(",\"hardware\":");
    text.push_str(&encoded);
  }

  let Ok(busy) = object(&moment.busy, FRACTION);
  let Ok(held) = object(&moment.held, FRACTION);
  let Ok(restarts) = object(&moment.restarts, WHOLE_NUMBER);
  let Ok(crashes) = object(&moment.crashes, WHOLE_NUMBER);

  text.push_str(&format!(
    ",\"busy\":{busy},\"held\":{held},\"restarts\":{restarts},\"crashes\":{crashes}}}"
  ));

  Ok(text)
}

fn serialize_energy(moment: &Moment, text: &mut String) -> Result<(), Never> {
  match moment.energy {
    Some(WattHours(energy)) => text.push_str(&format!(",\"energy\":{energy:.3}")),
    None => {}
  }

  match moment.draw {
    Some(draw) => text.push_str(&format!(",\"draw\":{draw:.2}")),
    None => {}
  }

  Ok(())
}

fn serialize_encoded_power(
  moment: &Moment,
  text: &mut String,
) -> Result<Option<String>, EncodingError> {
  match moment.gpu {
    Some(gpu) => text.push_str(&format!(",\"gpu\":{gpu:.2}")),
    None => {}
  }

  match moment.percent {
    Some(percent) => text.push_str(&format!(",\"percent\":{percent}")),
    None => {}
  }

  match &moment.power {
    Power {
      sample: Sample::Periodic,
      supply: None,
      full: None,
      design: None,
      profile: None,
      brightness_percent: None,
      refresh_millihertz: None,
      boot: None,
      build: None,
      monotonic_ns: None,
    } => Ok(None),
    recorded => serde_json::to_string(recorded).map(Some),
  }
}

fn object(named: &[(String, f64)], places: u32) -> Result<String, Never> {
  let Ok(places_2) = index(places);
  let mut text = String::from("{");
  let mut separator = "";

  for (named_2, amount) in named {
    let Ok(named_3) = json_string(named_2);

    text.push_str(&format!(
      "{separator}{named}:{amount:.places$}",
      named = named_3,
      places = places_2
    ));
    separator = ",";
  }

  text.push('}');

  Ok(text)
}
