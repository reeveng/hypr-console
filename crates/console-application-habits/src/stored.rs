//! Read the recorder's state under explicit file and field size limits.

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use console_operating_system_atomic_writes::filesystem::{FileSystem, open_read_only};
use console_core_number_conversion::index;
use console_operating_system::Effect;
use serde::{Deserialize, Deserializer, de};

use crate::Failure;

pub(crate) struct Text<const LIMIT: u32>(pub String);

impl<'de, const LIMIT: u32> Deserialize<'de> for Text<LIMIT> {
  fn deserialize<D: Deserializer<'de>>(decoder: D) -> std::result::Result<Self, D::Error> {
    let value = String::deserialize(decoder)?;
    let Ok(limit) = index(LIMIT);

    match value.len().cmp(&limit) {
      Ordering::Greater => Err(de::Error::custom(
        "the recorded text exceeds its byte limit",
      )),
      Ordering::Equal | Ordering::Less => Ok(Self(value)),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read<Value: de::DeserializeOwned, Dependency: FileSystem>(
  path: &Path,
  limit: u32,
) -> impl Effect<Option<Value>, Failure, Dependency> {
  move |files: &mut Dependency| {
    let file = match open_read_only(path).run(files) {
      Ok(file) => file,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => return Ok(None),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          return Err(Box::from(fault));
        }
      },
    };
    let bytes = console_core_bounded_reads::run(file, console_core_bounded_reads::bytes(limit))?;
    serde_json::from_slice(&bytes).map(Some).map_err(Box::from)
  }
}
