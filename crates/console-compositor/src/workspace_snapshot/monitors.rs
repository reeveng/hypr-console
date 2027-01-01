//! Monitor records carried by a workspace snapshot.

use super::Monitor;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(remote = "Monitor", deny_unknown_fields)]
struct Record {
  named: String,
  size: Option<(i64, i64)>,
  scale: Option<f64>,
  refresh: Option<f64>,
  transform: Option<i64>,
}

#[derive(Serialize)]
#[serde(transparent)]
struct Borrowed<'a>(#[serde(with = "Record")] &'a Monitor);

#[derive(Deserialize)]
#[serde(transparent)]
struct Owned(#[serde(with = "Record")] Monitor);

pub fn serialize<S: Serializer>(monitors: &[Monitor], serializer: S) -> Result<S::Ok, S::Error> {
  serializer.collect_seq(monitors.iter().map(Borrowed))
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Monitor>, D::Error> {
  let records = Vec::<Owned>::deserialize(deserializer)?;
  Ok(records.into_iter().map(|record| record.0).collect())
}
