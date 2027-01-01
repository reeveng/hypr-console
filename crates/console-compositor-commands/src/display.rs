//! Mode records shared by output commands and compositor snapshots.

use alloc::vec::Vec;
use console_core_display_modes::AvailableMode;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(remote = "AvailableMode", deny_unknown_fields)]
pub struct Mode {
  width: u32,
  height: u32,
  refresh_millihertz: u32,
}

#[derive(Serialize)]
#[serde(transparent)]
struct Borrowed<'a>(#[serde(with = "Mode")] &'a AvailableMode);

#[derive(Deserialize)]
#[serde(transparent)]
struct Owned(#[serde(with = "Mode")] AvailableMode);

pub fn serialize<S: Serializer>(
  modes: &[AvailableMode],
  serializer: S,
) -> Result<S::Ok, S::Error> {
  serializer.collect_seq(modes.iter().map(Borrowed))
}

pub fn deserialize<'de, D: Deserializer<'de>>(
  deserializer: D,
) -> Result<Vec<AvailableMode>, D::Error> {
  let records = Vec::<Owned>::deserialize(deserializer)?;
  Ok(records.into_iter().map(|record| record.0).collect())
}
