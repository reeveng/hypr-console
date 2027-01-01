//! Touchpad feedback for each controller profile. The defaults file and the
//! controller driver use different spellings for the same two choices.

use std::path::Path;

use console_core_schema::{Codec, Effect, Unknown};
use console_core_words::Words;

use crate::{Failure, LocalDefaults, NAMED, Preference, Setting, Toggle};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(key, written)]
pub enum Buzz {
  #[words(key = "on", written = "true")]
  On,
  #[words(key = "off", written = "false")]
  Off,
}

const DESKTOP: Toggle<Buzz> = Toggle {
  key: "controller-router-haptics",
  label: "Desktop",
  variants: Buzz::KEY_SCHEMA_VARIANTS,
};

const GAME_MODE: Toggle<Buzz> = Toggle {
  key: "controller-game-haptics",
  label: "Game Mode",
  variants: Buzz::KEY_SCHEMA_VARIANTS,
};

pub const ROUTER: Preference<Toggle<Buzz>> = Preference {
  key: DESKTOP.key,
  schema: DESKTOP,
  fallback: Buzz::Off,
};

pub const GAME: Preference<Toggle<Buzz>> = Preference {
  key: GAME_MODE.key,
  schema: GAME_MODE,
  fallback: Buzz::On,
};

#[must_use = "save the checked choice in the displayed defaults folder"]
pub fn save(
  folder: &Path,
  preference: &'static Preference<Toggle<Buzz>>,
  next: Buzz,
) -> impl Effect<(), Failure<Unknown>, LocalDefaults> {
  move |defaults: &mut LocalDefaults| {
    let value = preference.schema.encode(&next).map_err(Failure::Invalid)?;
    let setting = Setting {
      key: preference.key,
      value: &value,
    };
    crate::save_in(&folder.join(NAMED), setting)
      .run(defaults)
      .map_err(Failure::Unwritten)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::{Codec, laws};

  #[test]
  fn defaults_and_driver_words_stay_distinct() {
    for (buzz, key, written) in [(Buzz::On, "on", "true"), (Buzz::Off, "off", "false")] {
      assert_eq!(Buzz::WRITTEN_SCHEMA.decode(written), Ok(buzz));
      assert_eq!(buzz.written(), Ok(written));
      assert_eq!(ROUTER.schema.decode(key), Ok(buzz));
      assert_eq!(GAME.schema.decode(key), Ok(buzz));
      assert_eq!(laws::round_trip(&ROUTER.schema, &buzz), Ok(()));
      assert_eq!(laws::round_trip(&GAME.schema, &buzz), Ok(()));
    }

    for bad in ["true", "false", "1", "high", "on\noff"] {
      assert_eq!(ROUTER.schema.decode(bad), Err(Unknown::Encoding));
      assert_eq!(GAME.schema.decode(bad), Err(Unknown::Encoding));
    }
  }
}
