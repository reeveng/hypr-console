//! The setup file is separate from defaults. Only answers cross machines.
//! Machine stamps, backups, installation state and permission to apply stay local.

use super::{Configuration, invalid};
use console_core_schema::{Codec, Effect};
use console_device_preferences::setup::{self, Answers, Saved, SavedAnswers};
use console_operating_system_atomic_writes::{Reader, Stored, read};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::io;
use std::path::{Path, PathBuf};

pub(super) fn serialize<S: Serializer>(
  answers: &Answers,
  serializer: S,
) -> Result<S::Ok, S::Error> {
  let raw = Saved.encode(answers).map_err(serde::ser::Error::custom)?;
  raw.serialize(serializer)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
  deserializer: D,
) -> Result<Answers, D::Error> {
  let raw = SavedAnswers::deserialize(deserializer)?;
  Saved.decode(&raw).map_err(serde::de::Error::custom)
}

pub(super) fn load(home: Option<&Path>, files: &mut impl Reader) -> io::Result<Answers> {
  let Some(home) = home else {
    return Ok(Answers::new());
  };
  let Ok(state) = setup::state(home);
  let Ok(stored) = read(&state.join(setup::FILE)).run(files);
  match stored {
    Stored::Absent => Ok(Answers::new()),
    Stored::Failed(fault) => Err(io::Error::other(fault)),
    Stored::Text(body) => {
      let raw = serde_json::from_str(&body)?;
      Saved.decode(&raw)
    }
  }
}

impl Configuration {
  #[doc = "Prepare the private choices file before committing any import writes."]
  #[must_use]
  pub fn setup_update<'a, F: Reader>(
    &'a self,
    home: Option<&'a Path>,
  ) -> impl Effect<Option<(PathBuf, String)>, io::Error, F> + 'a {
    move |files: &mut F| {
      match self.setup.is_empty() {
        true => return Ok(None),
        false => {}
      }
      let home = home.ok_or_else(|| invalid("missing home for setup answers"))?;
      let mut local = load(Some(home), files)?;
      local.extend(&self.setup);
      let raw = Saved.encode(&local)?;
      let body = serde_json::to_string_pretty(&raw)?;
      let Ok(state) = setup::state(home);
      Ok(Some((state.join(setup::FILE), body)))
    }
  }
}
