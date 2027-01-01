//! Which alphabets this machine types.
//!
//! The keyboard ships an arrangement for every script wvkbd ever carried and
//! composes the keymap out of the system's own xkb symbols, so what a person
//! can type has never been the keyboard's limit. What decided it was a word on
//! the command line in a unit file: `--landscape-layers landscape,thai,...`,
//! written by whoever built the device, in a tree that names no one. Someone
//! who reads Greek had no way to say so and no reason to know there was
//! anything to say.
//!
//! So it is a setting, and this is where the setting lives. It is here rather
//! than in `console-input-keyboard` because that crate is GPL-3.0-or-later --
//! it is a port of wvkbd -- and the settings panel is AGPL like the rest of the
//! tree. The two sit beside each other and nothing in this workspace links
//! them. A list both of them have to agree on therefore cannot live in either,
//! and this crate is small enough to be the thing they agree through: the
//! keyboard reads it to build its walk, the panel reads it to draw the rows,
//! and neither spells an arrangement name.
//!
//! An alphabet is a script rather than a language. French and German are Latin
//! with a different xkb tag, and the keyboard's compose shelves already reach
//! their letters, so they are not choices here; a script that needs keys the
//! latin arrangement has not got is. What makes the difference is whether the
//! keyboard has an arrangement of its own for it, which is the same rule
//! `primary` marks over there.
//!
//! **Latin does not come off.** Every word this desktop says is English, every
//! address is latin, and a person who took it away would be holding a machine
//! that cannot type its own search box back. `read` puts it in front whatever
//! it was handed, which makes the row that would remove it a row that does
//! nothing rather than a way to brick the keyboard.
//!
//! ## Two keyboards, one word
//!
//! An alphabet carries an xkb name as well as an arrangement, because there
//! are two keyboards on this machine and switching language has to mean the
//! same thing on both. The one drawn on the screen wears an arrangement; a
//! keyboard someone plugged in wears a layout the compositor sets. They are
//! the same choice said twice, so they are one row here rather than two lists
//! that would have to be kept in step, and the walk a person steps through is
//! the same walk whichever board is under their hands.
//!
//! `crate::wearing` is what each one is wearing now, and it is per keyboard
//! rather than per machine: two boards on one desk are two people's habits as
//! often as one person's, and a switch on one that moved the other would be a
//! machine deciding they are the same hand.

use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_core_schema::{Catalog, Codec, Identity, Schema, Sentinel};
use console_device_preferences::{Preference, Store};
use std::collections::BTreeSet;

pub mod keyboard_socket;
pub mod wearing;

#[derive(Debug, PartialEq, Eq)]
pub struct Alphabet {
  pub key: &'static str,
  pub says: &'static str,
  pub upright: &'static str,
  pub width: &'static str,
  pub xkb: &'static str,
}

pub const LATIN: &str = "latin";

pub const EVERY: [Alphabet; 8] = [
  Alphabet {
    key: LATIN,
    says: "Latin",
    upright: "full",
    width: "landscape",
    xkb: US,
  },
  Alphabet {
    key: "arabic",
    says: "Arabic",
    upright: "arabic",
    width: "arabic",
    xkb: "ara",
  },
  Alphabet {
    key: "georgian",
    says: "Georgian",
    upright: "georgian",
    width: "georgian",
    xkb: "ge",
  },
  Alphabet {
    key: "greek",
    says: "Greek",
    upright: "greek",
    width: "greek",
    xkb: "gr",
  },
  Alphabet {
    key: "hebrew",
    says: "Hebrew",
    upright: "hebrew",
    width: "hebrew",
    xkb: "il",
  },
  Alphabet {
    key: "persian",
    says: "Persian",
    upright: "persian",
    width: "persian",
    xkb: "ir",
  },
  Alphabet {
    key: "cyrillic",
    says: "Russian",
    upright: "cyrillic",
    width: "cyrillic",
    xkb: "ru",
  },
  Alphabet {
    key: "thai",
    says: "Thai",
    upright: "thai",
    width: "thai",
    xkb: "th",
  },
];

pub const ALPHABETS: Catalog<Alphabet> = Catalog {
  entries: &EVERY,
  key: |item| item.key,
  label: |item| item.says,
};

pub const US: &str = "us";

#[doc = "An empty default follows the session. A remembered physical layout has priority."]
pub const LAYOUT: Preference<Sentinel<LayoutName>> = Preference {
  key: console_device_preferences::input::LAYOUT,
  schema: Sentinel {
    schema: LayoutName,
    none: "",
  },
  fallback: None,
};

pub struct LayoutName;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidLayout {
  Length,
  Character,
}

impl Schema for LayoutName {
  type Value = String;
  type Encoded = str;
  type Requirements = ();
  type Description = core::ops::RangeInclusive<u64>;
  type Error = InvalidLayout;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(1..=64)
  }

  fn check(&self, name: &String) -> Result<(), InvalidLayout> {
    let Ok(lengths) = self.describe();
    let size = u64::try_from(name.len()).map_err(|_| InvalidLayout::Length)?;
    lengths
      .contains(&size)
      .then_some(())
      .ok_or(InvalidLayout::Length)?;

    for byte in name.bytes() {
      match byte {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' => {}
        _ => return Err(InvalidLayout::Character),
      }
    }

    Ok(())
  }

  fn read(&self, name: &str, _: &mut ()) -> Result<String, InvalidLayout> {
    Ok(name.to_owned())
  }

  fn write(&self, name: &String, _: &mut ()) -> Result<String, InvalidLayout> {
    Ok(name.clone())
  }
}

pub const UNLESS_TOLD: &str = "latin,thai";

pub const SETTING: &str = "alphabets";

const SHELF_UPRIGHT: &str = "special";

const SHELF_ACROSS: &str = "landscapespecial";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
  Upright,
  Across,
}

pub fn one(key: &str) -> Result<Option<&'static Alphabet>, Never> {
  ALPHABETS.entry(key)
}

#[doc = "The first position of a key in the installed keyboard order."]
pub fn position(walk: &[&'static Alphabet], key: &str) -> Result<Option<u64>, Never> {
  Identity::<&str>::SCHEMA
    .position_by_key(walk, &key, |alphabet| alphabet.key)
    .run(&mut ())
}

pub fn latin() -> Result<&'static Alphabet, Never> {
  let [first, ..] = &EVERY;

  Ok(first)
}

#[doc = "An ordered set of installed alphabets. Latin always comes first."]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed(Vec<&'static Alphabet>);

impl Installed {
  pub fn alphabets(&self) -> Result<&[&'static Alphabet], Never> {
    Ok(&self.0)
  }

  fn keys(&self) -> Result<Vec<&'static str>, Never> {
    Ok(self.0.iter().map(|alphabet| alphabet.key).collect())
  }
}

pub struct AlphabetSet;

impl AlphabetSet {
  fn installed(&self, mut asked: BTreeSet<&str>) -> Result<Installed, Never> {
    let _ = asked.insert(LATIN);
    let Ok(all) = self.describe();
    let kept = all
      .iter()
      .flat_map(|alphabet| asked.get(alphabet.key).map(|_| alphabet))
      .collect();
    Ok(Installed(kept))
  }
}

impl Schema for AlphabetSet {
  type Value = Installed;
  type Description = &'static [Alphabet];
  type Encoded = str;
  type Error = Never;
  type Requirements = ();

  fn describe(&self) -> Result<Self::Description, Never> {
    ALPHABETS.describe()
  }

  fn check(&self, _: &Installed) -> Result<(), Never> {
    Ok(())
  }

  fn read(&self, said: &str, _: &mut ()) -> Result<Installed, Never> {
    self.installed(said.split(',').map(str::trim).collect())
  }

  fn write(&self, installed: &Installed, _: &mut ()) -> Result<String, Never> {
    let Ok(keys) = installed.keys();
    Ok(keys.join(","))
  }
}

pub fn read(said: &str) -> Result<Vec<&'static Alphabet>, Never> {
  let Ok(installed) = AlphabetSet.decode(said);
  Ok(installed.0)
}

pub fn preference() -> Result<Preference<AlphabetSet>, Never> {
  let Ok(fallback) = AlphabetSet.decode(UNLESS_TOLD);
  Ok(Preference {
    key: SETTING,
    schema: AlphabetSet,
    fallback,
  })
}

#[must_use = "read the selection from the supplied defaults store"]
pub fn current<Dependency: Store>() -> impl Effect<Vec<&'static Alphabet>, Never, Dependency> {
  |settings: &mut Dependency| {
    let Ok(alphabets) = preference();
    let Ok(selected) = alphabets.current().run(settings);
    Ok(selected.0)
  }
}

#[must_use = "normalize the selection before saving it"]
pub fn choose<Dependency: Store>(keys: &[&str]) -> impl Effect<(), Never, Dependency> {
  move |settings: &mut Dependency| {
    let Ok(alphabets) = preference();
    let asked = keys.iter().flat_map(|key| key.split(',')).map(str::trim);
    let Ok(selected) = AlphabetSet.installed(asked.collect());
    alphabets.choose(selected).run(settings)
  }
}

pub fn toggle(now: &[&'static Alphabet], key: &str) -> Result<Vec<&'static str>, Never> {
  let mut keys: BTreeSet<&str> = now.iter().map(|alphabet| alphabet.key).collect();

  match keys.take(key) {
    Some(_) => {}
    None => keys.extend(key.split(',').map(str::trim)),
  }

  let Ok(kept) = AlphabetSet.installed(keys);
  kept.keys()
}

pub fn walk(alphabets: &[&'static Alphabet], held: Orientation) -> Result<Vec<String>, Never> {
  let mut walk: Vec<String> = alphabets
    .iter()
    .map(|alphabet| match held {
      Orientation::Upright => alphabet.upright.to_string(),
      Orientation::Across => alphabet.width.to_string(),
    })
    .collect();

  walk.push(match held {
    Orientation::Upright => SHELF_UPRIGHT.to_string(),
    Orientation::Across => SHELF_ACROSS.to_string(),
  });

  Ok(walk)
}

pub fn describe(alphabets: &[&'static Alphabet]) -> Result<String, Never> {
  let says: Vec<&str> = alphabets.iter().map(|alphabet| alphabet.says).collect();

  Ok(says.join(", "))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::SentinelError::Inner;
  use std::collections::BTreeSet;

  fn keys(said: &str) -> Result<Vec<&'static str>, Never> {
    let Ok(kept) = read(said);

    Ok(kept.iter().map(|alphabet| alphabet.key).collect())
  }

  #[test]
  fn physical_layout_names_are_single_components_or_an_empty_override() {
    assert_eq!(LAYOUT.schema.decode(""), Ok(None));
    assert_eq!(LAYOUT.schema.encode(&None).as_deref(), Ok(""));
    assert_eq!(
      LAYOUT.schema.decode("../x"),
      Err(Inner(InvalidLayout::Character))
    );
    assert_eq!(
      LAYOUT.schema.decode(&"a".repeat(65)),
      Err(Inner(InvalidLayout::Length))
    );
    assert_eq!(
      LAYOUT.schema.encode(&Some(String::new())),
      Err(Inner(InvalidLayout::Length))
    );

    for alphabet in &EVERY {
      let name = Some(alphabet.xkb.to_owned());
      assert_eq!(
        console_core_schema::laws::round_trip(&LAYOUT.schema, &name),
        Ok(())
      );
    }
  }

  #[test]
  fn alphabet_sets_have_one_canonical_spelling() {
    let input = "thai,greek,missing,thai, greek ";
    let Ok(selected) = AlphabetSet.decode(input);
    assert_eq!(
      AlphabetSet.encode(&selected).as_deref(),
      Ok("latin,greek,thai")
    );
    assert_eq!(
      console_core_schema::laws::round_trip(&AlphabetSet, &selected),
      Ok(())
    );
    assert_eq!(
      console_core_schema::laws::idempotent(&AlphabetSet, input),
      Ok(())
    );
  }

  #[test]
  fn what_the_device_typed_before_this_was_a_setting_is_what_it_types_untold() {
    assert_eq!(keys(UNLESS_TOLD), Ok(vec![LATIN, "thai"]));
  }

  #[test]
  fn the_first_row_is_latin_which_is_what_lets_it_be_asked_for_infallibly() {
    let Ok(first) = latin();

    assert_eq!(first.key, LATIN);
    assert_eq!(
      first.xkb, US,
      "and it is what a keyboard no one has met wears"
    );
  }

  #[test]
  fn every_alphabet_carries_a_layout_the_compositor_would_take() {
    for alphabet in &EVERY {
      assert!(!alphabet.xkb.is_empty(), "{} has no xkb name", alphabet.key);

      for letter in alphabet.xkb.chars() {
        assert!(
          letter.is_ascii_lowercase(),
          "{} is not a layout name: {}",
          alphabet.key,
          alphabet.xkb
        );
      }
    }
  }

  #[test]
  fn latin_is_there_whatever_it_was_handed() {
    assert_eq!(keys("thai"), Ok(vec![LATIN, "thai"]));
    assert_eq!(keys(""), Ok(vec![LATIN]));
    assert_eq!(keys("nothing anyone has written"), Ok(vec![LATIN]));
  }

  #[test]
  fn the_row_that_would_take_latin_away_is_a_row_that_does_nothing() {
    let Ok(now) = super::read("latin,thai");
    let Ok(turned) = toggle(&now, LATIN);

    assert_eq!(turned, vec![LATIN, "thai"]);
  }

  #[test]
  fn pressing_one_that_is_not_there_adds_it_and_pressing_it_again_takes_it_off() {
    let Ok(now) = super::read(UNLESS_TOLD);
    let Ok(with) = toggle(&now, "greek");

    assert_eq!(with, vec![LATIN, "greek", "thai"]);

    let Ok(now_2) = super::read(&with.join(","));
    let Ok(without) = toggle(&now_2, "greek");

    assert_eq!(without, vec![LATIN, "thai"]);
  }

  #[test]
  fn an_alphabet_asked_for_twice_is_walked_once() {
    assert_eq!(keys("thai,thai,latin"), Ok(vec![LATIN, "thai"]));
  }

  #[test]
  fn the_shelf_of_symbols_is_the_last_thing_the_language_key_reaches() {
    let Ok(now) = super::read(UNLESS_TOLD);
    let Ok(across) = walk(&now, Orientation::Across);
    let Ok(upright) = walk(&now, Orientation::Upright);

    assert_eq!(across, vec!["landscape", "thai", "landscapespecial"]);
    assert_eq!(upright, vec!["full", "thai", "special"]);
  }

  #[test]
  fn no_two_alphabets_share_a_key_a_word_or_an_arrangement() {
    let keys: BTreeSet<&str> = EVERY.iter().map(|alphabet| alphabet.key).collect();
    let says: BTreeSet<&str> = EVERY.iter().map(|alphabet| alphabet.says).collect();
    let upright: BTreeSet<&str> = EVERY.iter().map(|alphabet| alphabet.upright).collect();
    let across: BTreeSet<&str> = EVERY.iter().map(|alphabet| alphabet.width).collect();

    assert_eq!(keys.len(), EVERY.len());
    assert_eq!(says.len(), EVERY.len());
    assert_eq!(upright.len(), EVERY.len());
    assert_eq!(across.len(), EVERY.len());
  }

  #[test]
  fn what_is_drawn_beside_the_row_is_the_alphabets_in_the_order_they_are_walked() {
    let Ok(now) = super::read("thai,greek");
    let Ok(said) = describe(&now);

    assert_eq!(said, "Latin, Greek, Thai");
  }
}
