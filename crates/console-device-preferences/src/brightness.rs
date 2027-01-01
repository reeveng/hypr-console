//! Portable backlight preferences. Levels are thousandths of the hardware
//! maximum. The sensor's learned bands stay on the machine that measured them.

use crate::{FACTORY, NAMED, Preference, Profile, profile};
use console_core_never::Never;
use console_core_schema::{Choices, Effect, Integer};
use console_core_words::Words;
use console_operating_system_atomic_writes::Reader;
use std::path::Path;

// Disjoint ranges keep at least one full step available even when separate
// edits, resets or imports change only one of the three assignments.
pub const MINIMUM: Preference<Integer> = Preference {
  key: "brightness-minimum",
  schema: Integer(49..=400),
  fallback: 49,
};

pub const MAXIMUM: Preference<Integer> = Preference {
  key: "brightness-maximum",
  schema: Integer(600..=977),
  fallback: 977,
};

pub const STEP: Preference<Integer> = Preference {
  key: "brightness-step",
  schema: Integer(10..=200),
  fallback: 92,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(as_str)]
pub enum Following {
  #[words(as_str = "yes")]
  Yes,
  #[words(as_str = "no")]
  No,
}

impl Following {
  pub fn other(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Yes => Self::No,
      Self::No => Self::Yes,
    })
  }
}

pub const FOLLOW: Preference<Choices<Following>> = Preference {
  key: "follow-light",
  schema: Following::SCHEMA,
  fallback: Following::Yes,
};

/// Older installations wrote one word under HOME, even with XDG_CONFIG_HOME
/// set. Keep that choice until the user saves a new one in defaults.
#[must_use = "read the user's choice before consulting inherited defaults"]
pub fn following<Files: Reader>(
  home: &Path,
  folder: &Path,
) -> impl Effect<Following, Never, Files> {
  move |files: &mut Files| match snapshot(home, folder, files) {
    Ok(value) => Ok(value),
    Err(fault) => {
      console_core_logging::warn!("follow-light: {fault}");
      Ok(Following::No)
    }
  }
}

pub fn snapshot(
  home: &Path,
  folder: &Path,
  files: &mut impl Reader,
) -> Result<Following, crate::Unread> {
  let user = profile::text(&folder.join(NAMED), files)?;
  let Ok(profile) = Profile::from_text(&user);
  let Ok(override_value) = profile.value(FOLLOW.key);
  match override_value {
    Some(value) => {
      let Ok(choice) = FOLLOW.read(Some(value));
      return Ok(choice);
    }
    None => {}
  }

  let Ok(legacy) = console_device_locations::Base::Configuration.application_under(home);
  let previous = profile::text(&legacy.join(FOLLOW.key), files)?;
  let choice = match previous.trim() {
    "" => {
      let factory = profile::text(&folder.join(FACTORY), files)?;
      let Ok(profile) = Profile::from_text(&factory);
      let Ok(choice) = FOLLOW.resolve(&profile);
      choice
    }
    word => {
      let Ok(choice) = FOLLOW.read(Some(word));
      choice
    }
  };
  Ok(choice)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::{Codec, laws};

  #[test]
  fn bounds_and_step_keep_the_panel_in_its_safe_range() {
    for (field, below, above) in [(MINIMUM, 48, 401), (MAXIMUM, 599, 978), (STEP, 9, 201)] {
      for value in [
        *field.schema.0.start(),
        *field.schema.0.end(),
        field.fallback,
      ] {
        assert_eq!(laws::round_trip(&field.schema, &value), Ok(()));
      }
      assert!(field.schema.encode(&below).is_err());
      assert!(field.schema.encode(&above).is_err());
      assert!(field.schema.decode("1\nother=10").is_err());
    }
    for state in Following::VARIANTS {
      assert_eq!(laws::round_trip(&FOLLOW.schema, state), Ok(()));
    }
    assert!(FOLLOW.schema.decode("yes\nno").is_err());
  }

  #[test]
  fn an_explicit_choice_supersedes_legacy_and_factory_settings()
  -> Result<(), Box<dyn std::error::Error>> {
    use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole_with_folders};
    use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

    let root = LocalTemporaryDirectories::run(private("brightness-layers"))?;
    let home = root.join("home");
    let folder = root.join("xdg/console");
    let Ok(old) = console_device_locations::Base::Configuration.application_under(&home);
    let mut files = LocalFiles;
    whole_with_folders(&folder.join(FACTORY), b"follow-light=no\n").run(&mut files)?;
    assert_eq!(snapshot(&home, &folder, &mut files)?, Following::No);
    whole_with_folders(&old.join(FOLLOW.key), b"yes\n").run(&mut files)?;
    assert_eq!(snapshot(&home, &folder, &mut files)?, Following::Yes);
    whole_with_folders(&folder.join(NAMED), b"follow-light=no\n").run(&mut files)?;
    assert_eq!(snapshot(&home, &folder, &mut files)?, Following::No);
    whole_with_folders(&folder.join(NAMED), &[0xff]).run(&mut files)?;
    assert!(snapshot(&home, &folder, &mut files).is_err());
    assert_eq!(following(&home, &folder).run(&mut files), Ok(Following::No));
    filesystem::remove_folder_tree(&root).run(&mut files)?;
    Ok(())
  }
}
