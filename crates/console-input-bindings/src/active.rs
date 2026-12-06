//! Which input someone is using, and the one line that remembers it.
//!
//! The last press wins. Not a setting, not a device that is plugged in, and
//! not a mode anyone puts the machine into: whichever of the two hands last
//! did something is the one the guide reads out and the one the setup screen
//! opens on. A keyboard on the desk beside a handheld no one has touched in an
//! hour is still the keyboard, because pressing a key is the whole of what
//! saying so consists of.
//!
//! Only meaningful activity counts. A pad that is merely being held sends
//! events without anyone meaning anything by them -- a stick drifting on its
//! center, a trigger resting a few units off zero -- and a machine that
//! switched screens because of that would be reading the table rather than the
//! person. So it is a press, on a button or a key, and nothing else moves it.
//!
//! ## One word in a file, and why it is not carried live
//!
//! `~/.local/state/console/input`. The daemon writes it whenever the answer
//! changes, and once at startup with whatever it read back -- which is not the
//! same as writing nothing. A daemon that has never seen the hand change is
//! indistinguishable, from outside, from a daemon that is not recording the
//! hand at all, and one of those two is a fault. The two screens that care
//! read it at the moment they open.
//!
//! It could have gone through `console-events`, which is how everything else
//! on this machine hears about something changing, and it deliberately does
//! not. NoOne wants a live one. The guide and the setup screen are read while
//! they are up, and a page that moved under someone's eyes because they
//! reached for the other hand is worse than a page that stayed where it was
//! put. What they want is where to open, which is a question asked once, and
//! the file answers it without a daemon having to be up.
//!
//! State rather than config, because no one chose it. Nothing reads it as a
//! preference and nothing offers to change it: a machine that lost the file is
//! a machine that starts on the pad, which is what the device is. It is the
//! answer only until the first press of a session -- someone who left the
//! desktop typing comes back to a guide about keys, and picking the machine up
//! settles it the other way before they have read a line of it.
//!
//! The word is [`Input::word`], so the file and `buttons.toml` spell it the
//! same way.

use console_core_atomic_writes::LocalFiles;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use crate::Unbound;
use crate::bound::Input;

pub const NAMED: &str = "input";

pub const FIRST: Input = Input::Pad;

pub fn path_in(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_core_places::Base::State.application_under(home);

  Ok(ours.join(NAMED))
}

pub fn of(text: &str) -> Result<Input, Never> {
  let word = text.trim();

  let found = crate::bound::EVERY.into_iter().find(|input| {
    let Ok(spelled) = input.word();

    spelled == word
  });

  Ok(match found {
    Some(input) => input,
    None => FIRST,
  })
}

pub fn read(home: &Path) -> Result<Input, Never> {
  let Ok(at) = path_in(home);
  let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(&at));
  let Ok(text) = held.text();

  match text {
    Some(text_2) => of(&text_2),
    None => Ok(FIRST),
  }
}

pub fn remember(home: &Path, on: Input) -> Result<(), Unbound> {
  let Ok(at) = path_in(home);

  let under = match at.parent() {
    Some(under) => under,
    None => return Err(Unbound::Rootless),
  };

  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    under,
  ))
  .map_err(|fault| Unbound::Holding(under.to_path_buf(), fault))?;

  let Ok(word) = on.word();

  LocalFiles::run(console_core_atomic_writes::whole(&at, word.as_bytes()))
    .map_err(Unbound::Writing)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn scratch(
    test: &str,
  ) -> Result<std::path::PathBuf, console_core_temporary_directories::Unmade> {
    console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(&format!("bindings-{test}")),
    )
  }

  #[test]
  fn a_word_that_names_an_input_is_that_input() {
    assert_eq!(of("pad"), Ok(Input::Pad));
    assert_eq!(of("keyboard\n"), Ok(Input::Keyboard));
  }

  #[test]
  fn a_word_that_names_nothing_is_the_machine_itself() {
    assert_eq!(of("mouse"), Ok(Input::Pad));
    assert_eq!(of(""), Ok(Input::Pad));
  }

  #[test]
  fn a_machine_no_one_has_typed_at_starts_on_the_pad() -> Result<(), Box<dyn Error>> {
    let home = scratch("a_machine_no_one_has_typed_at_starts_on_the_pad")?;

    assert_eq!(read(&home), Ok(Input::Pad));

    Ok(())
  }

  #[test]
  fn what_was_last_pressed_is_what_it_comes_back_to() -> Result<(), Box<dyn Error>> {
    let home = scratch("what_was_last_pressed_is_what_it_comes_back_to")?;

    remember(&home, Input::Keyboard)?;

    assert_eq!(read(&home), Ok(Input::Keyboard));

    remember(&home, Input::Pad)?;

    assert_eq!(read(&home), Ok(Input::Pad));

    Ok(())
  }

  #[test]
  fn the_word_on_the_file_is_the_word_everything_else_spells() -> Result<(), Box<dyn Error>> {
    let home = scratch("the_word_on_the_file_is_the_word_everything_else_spells")?;

    remember(&home, Input::Keyboard)?;

    let Ok(at) = path_in(&home);
    let text = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&at),
    )?;

    assert_eq!(text, "keyboard");

    Ok(())
  }
}
