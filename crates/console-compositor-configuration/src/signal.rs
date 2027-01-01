//! Decode per-connector signal preferences at the configuration boundary.

use console_core_display_modes::{DynamicRange, SignalSettings, SyncMode};
use console_core_schema::{Choices, Codec, Variant};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const ADAPTIVE_SYNC: Choices<SyncMode> = Choices(&[
  Variant {
    encoded: "default",
    value: SyncMode::Default,
  },
  Variant {
    encoded: "off",
    value: SyncMode::Off,
  },
  Variant {
    encoded: "on",
    value: SyncMode::On,
  },
]);

pub const HDR: Choices<DynamicRange> = Choices(&[
  Variant {
    encoded: "sdr",
    value: DynamicRange::Sdr,
  },
  Variant {
    encoded: "hdr10",
    value: DynamicRange::Hdr10,
  },
]);

pub(super) fn unchanged(settings: &SignalSettings) -> bool {
  *settings == SignalSettings::default()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(remote = "SignalSettings", deny_unknown_fields, default)]
pub(super) struct Settings {
  #[serde(deserialize_with = "read_sync", serialize_with = "write_sync")]
  adaptive_sync: SyncMode,
  #[serde(deserialize_with = "read_range", serialize_with = "write_range")]
  hdr: DynamicRange,
}

fn read_sync<'de, D: Deserializer<'de>>(input: D) -> Result<SyncMode, D::Error> {
  let word = String::deserialize(input)?;
  ADAPTIVE_SYNC
    .decode(&word)
    .map_err(|_| serde::de::Error::custom("invalid adaptive_sync"))
}

fn read_range<'de, D: Deserializer<'de>>(input: D) -> Result<DynamicRange, D::Error> {
  let word = String::deserialize(input)?;
  HDR
    .decode(&word)
    .map_err(|_| serde::de::Error::custom("invalid hdr"))
}

fn write_sync<S: Serializer>(value: &SyncMode, output: S) -> Result<S::Ok, S::Error> {
  let word = ADAPTIVE_SYNC
    .spelling(value)
    .map_err(|_| serde::ser::Error::custom("invalid adaptive_sync"))?;
  output.serialize_str(word)
}

fn write_range<S: Serializer>(value: &DynamicRange, output: S) -> Result<S::Ok, S::Error> {
  let word = HDR
    .spelling(value)
    .map_err(|_| serde::ser::Error::custom("invalid hdr"))?;
  output.serialize_str(word)
}
