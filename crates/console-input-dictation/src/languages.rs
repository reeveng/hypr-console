//! Which language the paddle is listening for.
//!
//! It used to be asked of the recording every time, on the grounds that which
//! language is being spoken is a thing the recording knows and a button does
//! not. That is true of a sentence and false of a word.
//!
//! Detection is a guess made on what was said, and most of what is said to
//! this paddle is one or two words into a search box. There is not enough of
//! them to guess from, and what whisper guesses when there is not enough is
//! English -- so a Dutch word comes back as the English word it sounds nearest
//! to, and a Thai one comes back as English letters spelling the sound of it.
//! Which is the case the button is pressed in most, failing in the way that is
//! hardest to see: it is a word, it is spelled correctly, and it is the wrong
//! word.
//!
//! So it can be told instead. Someone writing Dutch all afternoon says so
//! once, and every press that afternoon is read as Dutch. It is also half the
//! wait: detection is a whole extra pass of the encoder, measured on this
//! device at 2.7 seconds asked against 1.4 told.
//!
//! Asking is still what it does until it is told otherwise. There is no
//! language to default to that is not wrong for two of the three, and a guess
//! that is sometimes wrong is better than a setting that is always wrong for
//! someone.

use console_core_never::Never;
use console_core_schema::Catalog;
use console_device_preferences::{LocalDefaults, Preference};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language {
  pub key: &'static str,
  pub says: &'static str,
}

const AUTOMATIC: Language = Language {
  key: "auto",
  says: "Automatic",
};

pub const EVERY: [Language; 4] = [
  AUTOMATIC,
  Language {
    key: "en",
    says: "English",
  },
  Language {
    key: "nl",
    says: "Dutch",
  },
  Language {
    key: "th",
    says: "Thai",
  },
];

pub const UNLESS_TOLD: &str = AUTOMATIC.key;

pub const DICTATION: Preference<Catalog<Language>> = Preference {
  key: "dictation",
  fallback: &AUTOMATIC,
  schema: Catalog {
    entries: &EVERY,
    key: |language| language.key,
    label: |language| language.says,
  },
};

pub fn current() -> Result<String, Never> {
  let Ok(language) = LocalDefaults::run(DICTATION.current());
  Ok(language.key.to_owned())
}

pub fn one(key: &str) -> Result<Option<&'static Language>, Never> {
  DICTATION.schema.entry(key)
}

pub fn choose(key: &str) -> Result<(), Never> {
  LocalDefaults::run(DICTATION.choose_encoded(key))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::{BTreeMap, btree_map::Entry};

  #[test]
  fn every_registered_language_round_trips() {
    for language in &EVERY {
      assert_eq!(
        console_core_schema::laws::round_trip(&DICTATION.schema, &language),
        Ok(())
      );
    }
  }

  #[test]
  fn the_one_used_when_nothing_has_been_chosen_is_one_of_them() {
    assert_eq!(one(UNLESS_TOLD), Ok(Some(&AUTOMATIC)));
    assert_eq!(one("elvish"), Ok(None));
  }

  #[test]
  fn every_language_is_named_the_way_the_hearing_names_it() {
    for language in &EVERY {
      assert!(
        matches!(
          language.key.as_bytes(),
          b"auto" | [b'a'..=b'z', b'a'..=b'z']
        ),
        "{} is not a language whisper takes",
        language.key
      );
    }
  }

  #[test]
  fn deciding_for_itself_is_offered_and_offered_first() {
    assert_eq!(
      EVERY.first().map(|language| language.key),
      Some(UNLESS_TOLD)
    );
  }

  #[test]
  fn every_language_is_named_once() {
    let mut seen = BTreeMap::new();
    let mut twice: Vec<&str> = Vec::new();

    for language in EVERY {
      match seen.entry(language.key) {
        Entry::Vacant(first) => {
          first.insert(());
        }
        Entry::Occupied(_) => twice.push(language.key),
      }
    }

    assert!(twice.is_empty(), "{twice:?} is named twice");
  }

  #[test]
  fn chinese_is_not_offered() {
    assert_eq!(one("zh"), Ok(None));
  }
}
