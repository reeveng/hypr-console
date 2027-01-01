//! Only the hardware portion of compositor.json can cross a settings boundary.
//! Validate the local document before extracting it or replacing any fields.

use super::{MAX_FILE_BYTES, OutputDocument, Settings, VERSION, VirtualOutput};
use console_core_display_modes::SignalSettings;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_schema::{Codec, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io;

pub struct HardwareSchema;
pub const HARDWARE: HardwareSchema = HardwareSchema;

const FIELDS: [&str; 6] = [
  "version",
  "additional_drm_cards",
  "output_scale_percent",
  "outputs",
  "touchscreens",
  "virtual_outputs",
];

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hardware {
  version: u16,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub additional_drm_cards: Vec<u8>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub output_scale_percent: Option<u16>,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  outputs: BTreeMap<String, OutputDocument>,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub touchscreens: BTreeMap<String, Option<String>>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub virtual_outputs: Vec<VirtualOutput>,
}

impl Default for Hardware {
  fn default() -> Self {
    Self {
      version: VERSION,
      additional_drm_cards: Vec::new(),
      output_scale_percent: None,
      outputs: BTreeMap::new(),
      touchscreens: BTreeMap::new(),
      virtual_outputs: Vec::new(),
    }
  }
}

fn local(bytes: &[u8]) -> io::Result<Map<String, Value>> {
  let _checked = Settings::decode(bytes)?;
  serde_json::from_slice(bytes).map_err(invalid)
}

fn invalid(error: serde_json::Error) -> io::Error {
  io::Error::new(io::ErrorKind::InvalidData, error)
}

impl Hardware {
  pub fn extract(bytes: &[u8]) -> io::Result<Self> {
    let mut document = local(bytes)?;
    document.retain(|key, _| FIELDS.contains(&key.as_str()));
    let hardware = serde_json::from_value(Value::Object(document)).map_err(invalid)?;
    HARDWARE.check(&hardware)?;
    Ok(hardware)
  }

  /// Replace the complete hardware section, including removal of stale settings.
  /// The local file remains the only source of bindings, scripts and hooks.
  pub fn merge_into(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut document = local(bytes)?;
    let encoded = HARDWARE.encode(self)?;
    let fields: Map<String, Value> = serde_json::from_str(&encoded).map_err(invalid)?;
    for key in FIELDS {
      let _previous = document.remove(key);
    }
    document.extend(fields);
    let merged = serde_json::to_vec(&document).map_err(invalid)?;
    let _checked = Settings::decode(&merged)?;
    Ok(merged)
  }

  pub fn signal(&self, connector: &str) -> Result<SignalSettings, Never> {
    Ok(match self.outputs.get(connector) {
      Some(output) => output.signal,
      None => SignalSettings::default(),
    })
  }

  pub fn signal_mut(&mut self, connector: String) -> Result<&mut SignalSettings, Never> {
    Ok(&mut self.outputs.entry(connector).or_default().signal)
  }

  pub fn mirror(&self, connector: &str) -> Result<Option<&str>, Never> {
    Ok(
      self
        .outputs
        .get(connector)
        .and_then(|output| output.mirror.as_deref()),
    )
  }

  pub fn set_mirror(&mut self, connector: String, source: Option<String>) -> Result<(), Never> {
    self.outputs.entry(connector).or_default().mirror = source;
    Ok(())
  }
}

impl Schema for HardwareSchema {
  type Value = Hardware;
  type Encoded = str;
  type Requirements = ();
  type Error = io::Error;
  type Description = &'static [&'static str];

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(&FIELDS)
  }

  fn read(&self, encoded: &str, _: &mut ()) -> io::Result<Hardware> {
    let Ok(limit) = index(MAX_FILE_BYTES);
    match encoded.len().cmp(&limit) {
      std::cmp::Ordering::Greater => return Err(io::ErrorKind::FileTooLarge.into()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    }
    // serde also accepts positional arrays for structs. Require a named document.
    match encoded.trim_start().as_bytes().first() {
      Some(b'{') => serde_json::from_str(encoded).map_err(invalid),
      None | Some(_) => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "expected a hardware object",
      )),
    }
  }

  fn check(&self, value: &Hardware) -> io::Result<()> {
    // Includes the same connector, mode, route and mirror checks as a reload.
    let bytes = serde_json::to_vec(value).map_err(invalid)?;
    let _checked = Settings::decode(&bytes)?;
    Ok(())
  }

  fn write(&self, value: &Hardware, _: &mut ()) -> io::Result<String> {
    serde_json::to_string(value).map_err(invalid)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_display_modes::{DynamicRange, SyncMode};

  #[test]
  fn hardware_round_trips_without_carrying_local_authority() -> io::Result<()> {
    let local = br#"{
      "version":1,"$schema":"./compositor.schema.json","focus_policy":"click_to_focus",
      "scripts":[{"name":"init","program":"private","args":["a|b"]}],
      "on_start":["init"],"on_reload":["init"],"bindings":[],
      "outputs":{"eDP-1":{"mode":{"width":1280,"height":800},"transform":1,
        "position":{"x":-20,"y":0},"scale_percent":125,"signal":{"adaptive_sync":"on"}},
        "card2:DP-1":{"mirror":"eDP-1","signal":{"hdr":"hdr10"}}},
      "additional_drm_cards":[2],"output_scale_percent":120,
      "touchscreens":{"Pen, left|right":"card2:DP-1","Off":null},
      "virtual_outputs":[{"width":1280,"height":720}]
    }"#;
    let extracted = Hardware::extract(local)?;
    let text = HARDWARE.encode(&extracted)?;
    let decoded = HARDWARE.decode(&text)?;
    assert!(decoded == extracted);
    assert!(!text.contains("private"));
    let Ok(signal) = decoded.signal("card2:DP-1");
    assert!(signal.hdr == DynamicRange::Hdr10);
    let Ok(signal) = decoded.signal("eDP-1");
    assert!(signal.adaptive_sync == SyncMode::On);
    assert_eq!(decoded.mirror("card2:DP-1"), Ok(Some("eDP-1")));
    assert_eq!(decoded.touchscreens.get("Off"), Some(&None));
    assert_eq!(decoded.additional_drm_cards, [2]);
    assert_eq!(decoded.virtual_outputs.len(), 1);
    let before: Value = serde_json::from_slice(local)?;
    let merged = Hardware::default().merge_into(local)?;
    let after: Value = serde_json::from_slice(&merged)?;
    for key in [
      "$schema",
      "scripts",
      "on_start",
      "on_reload",
      "bindings",
      "focus_policy",
    ] {
      assert_eq!(before.get(key), after.get(key));
      assert!(serde_json::from_str::<Value>(&text)?.get(key).is_none());
    }
    assert!(Hardware::extract(&merged)? == Hardware::default());
    Ok(())
  }

  #[test]
  fn refuses_executable_fields_and_invalid_hardware_on_both_boundaries() {
    for text in [
      r#"{"version":1,"scripts":[]}"#,
      r#"{"version":1,"on_reload":[]}"#,
      r#"{"version":1,"bindings":[]}"#,
      r#"{"version":1,"outputs":{"A":{"mirror":"B"},"B":{"mirror":"A"}}}"#,
      r#"{"version":1,"outputs":{"A":{"signal":{"hdr":"on"}}}}"#,
      r#"{"version":1,"additional_drm_cards":[1,1]}"#,
      r#"{"version":1,"virtual_outputs":[{"width":0,"height":720}]}"#,
      r#"{"version":1,"touchscreens":{"pen":" "}}"#,
      r#"{"version":2}"#,
      r#"[1]"#,
    ] {
      assert!(HARDWARE.decode(text).is_err(), "{text}");
    }
    let mut invalid = Hardware::default();
    invalid.additional_drm_cards.push(64);
    assert!(HARDWARE.encode(&invalid).is_err());
    assert!(invalid.merge_into(br#"{"version":1}"#).is_err());
    assert!(
      Hardware::default()
        .merge_into(br#"{"version":1,"on_start":["missing"]}"#)
        .is_err()
    );
  }
}
