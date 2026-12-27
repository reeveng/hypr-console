//! The keyboard carries Thai, and did not lose the latin arrangements to it.
//!
//! She writes Thai, and the on-screen keyboard is the only keyboard this device
//! has. Thai is not the latin keyboard with accents on it: every key carries a
//! Thai letter and the shift level carries a second one rather than a capital,
//! so it is a layer of its own and the layer key is what reaches it.
//!
//! Asked of the program rather than of the table it is built from, because the
//! table is not the only thing between a layer existing and a person reaching
//! it: `named` has to find it by the word the walk uses, and `--list-layers` is
//! what a person would run to find that word out. Running it asks both at once.
//!
//! The walk used to be on the unit's command line and this asked the unit for
//! it. LayoutKind alphabets this machine types is a setting now --
//! `console_input_alphabets` is the list the panel writes and this reads -- so
//! the question moved with it: every arrangement anyone can choose has to be
//! one the keyboard has, or a row in the settings would be a row that does
//! nothing and says nothing about it.
//!
//! ## It used to live in `console-manifest-engine` and skip
//!  This was `crates/console-manifest-engine/tests/the_keyboard.rs`, which ran
//! the keyboard the tree carried at `files/usr/local/bin/console-keyboard` and
//! said "skipped: no keyboard in this tree" when there was none. That was right
//! while the keyboard was a compiled C binary committed to the tree and absent
//! from the public copy.  The device builds its own keyboard now and nothing is
//! carried, so the file that check looked for is never there and the check had
//! stopped running altogether -- silently, in the way it was written to be
//! silent for a different reason. Thai was the argument the whole keyboard
//! rests on, and it was the one thing nothing was asking any more.  Here rather
//! than there because `env!("CARGO_BIN_EXE_console-keyboard")` is the path to
//! the program this workspace just built, and it is only spelled that way
//! inside the crate that builds it. The other half of the old file -- whether
//! this machine has fonts that draw Thai -- stayed with the manifest, which is
//! where `[packages]` is.

use console_core_never::Never;
use console_input_keyboard_service::layout::Kind;
use std::collections::BTreeSet;
use std::error::Error;

type Failure = Box<dyn Error>;

#[cfg(test)]
fn layers() -> Result<BTreeSet<String>, Failure> {
  let listed = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) =
        console_core_external_programs::command_for(env!("CARGO_BIN_EXE_console-keyboard"));
      prepared_command
    }
    .arg("--list-layers"),
  )?;

  assert!(
    listed.status.success(),
    "--list-layers did not answer: {listed:?}"
  );

  let names = std::str::from_utf8(&listed.stdout)?;

  Ok(names.split_whitespace().map(str::to_string).collect())
}

#[test]
fn the_keyboard_knows_thai() -> Result<(), Failure> {
  let layers = layers()?;
  assert!(
    layers.iter().any(|layer| layer == "thai"),
    "the keyboard has no thai layer, only {layers:?}. It is the only keyboard on this device \
         and she writes Thai."
  );

  Ok(())
}

#[test]
fn the_latin_layers_are_still_there() -> Result<(), Failure> {
  let layers = layers()?;

  for wanted in ["full", "landscape", "landscapespecial", "special"] {
    assert!(
      layers.contains(wanted),
      "the keyboard lost its {wanted} layer, and has {layers:?}"
    );
  }

  Ok(())
}

#[test]
fn every_alphabet_someone_can_choose_is_one_the_keyboard_has() -> Result<(), Failure> {
  let layers = layers()?;

  for alphabet in &console_input_alphabets::EVERY {
    for wanted in [alphabet.upright, alphabet.width] {
      assert!(
        layers.contains(wanted),
        "the settings panel offers {}, which walks the {wanted} arrangement, and the \
                 keyboard has {layers:?}. A layer no one can find is dropped without a word, so \
                 choosing that alphabet would do nothing and say nothing.",
        alphabet.says
      );
    }
  }

  Ok(())
}

#[test]
fn the_shelf_of_symbols_is_reachable_from_either_way_up() -> Result<(), Failure> {
  let layers = layers()?;
  let Ok(chosen) = console_input_alphabets::read(console_input_alphabets::UNLESS_TOLD);

  for holding in [
    console_input_alphabets::Orientation::Upright,
    console_input_alphabets::Orientation::Across,
  ] {
    let Ok(walk) = console_input_alphabets::walk(&chosen, holding);

    for one in &walk {
      assert!(
        layers.contains(one),
        "the walk this machine types with asks for {one}, and the keyboard has {layers:?}"
      );
    }
  }

  Ok(())
}

#[test]
fn every_alphabet_someone_can_choose_can_put_the_insertion_point_where_they_want_it()
-> Result<(), Failure> {
  let arrows = [
    (console_input_keyboard_service::layout::key::UP, "up"),
    (console_input_keyboard_service::layout::key::DOWN, "down"),
    (console_input_keyboard_service::layout::key::LEFT, "left"),
    (console_input_keyboard_service::layout::key::RIGHT, "right"),
  ];

  for alphabet in &console_input_alphabets::EVERY {
    check_alphabet(alphabet, &arrows)?;
  }

  Ok(())
}

fn check_alphabet(
  alphabet: &console_input_alphabets::Alphabet,
  arrows: &[(u32, &str)],
) -> Result<(), Failure> {
  for wanted in [alphabet.upright, alphabet.width] {
    check_arrangement(wanted, arrows, alphabet)?;
  }

  Ok(())
}

fn check_arrangement(
  wanted: &str,
  arrows: &[(u32, &str)],
  alphabet: &console_input_alphabets::Alphabet,
) -> Result<(), Failure> {
  let Ok(named) = console_input_keyboard_service::layout::find_layout(wanted);
  let which = named.ok_or(format!("no arrangement called {wanted}"))?;
  let Ok(layout) = console_input_keyboard_service::layout::of(which);

  let codes: BTreeSet<_> = layout
    .keys
    .iter()
    .flat_map(|key| {
      let Ok(code) = key_code(key);

      code
    })
    .collect();

  for (code, arrow) in arrows {
    codes.contains(code).then_some(()).ok_or_else(|| {
      format!(
        "{} uses the {wanted} arrangement, which has no {arrow} key",
        alphabet.says
      )
    })?;
  }

  Ok(())
}

fn key_code(key: &console_input_keyboard_service::layout::Key) -> Result<Option<u32>, Never> {
  Ok(match key.kind {
    Kind::Code { code, .. } => Some(code),
    Kind::Pad
    | Kind::EndRow
    | Kind::Mod(_)
    | Kind::Copy { .. }
    | Kind::Layout(_)
    | Kind::Back
    | Kind::Next
    | Kind::Language
    | Kind::Symbols
    | Kind::Compose => None,
  })
}
