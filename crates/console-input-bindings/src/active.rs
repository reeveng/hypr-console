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
//! [`Input::SCHEMA`] gives this file and `buttons.toml` the same spelling.

use console_operating_system_atomic_writes::filesystem::{FileSystem, create_folders};
use console_operating_system_atomic_writes::{Effect, Reader, Writer};
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_schema::{Codec, Unknown};

use crate::Unbound;
use crate::bound::Input;

pub const NAMED: &str = "input";

pub const FIRST: Input = Input::Pad;

pub fn path_in(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = console_device_locations::Base::State.application_under(home);

  Ok(ours.join(NAMED))
}

pub fn of(text: &str) -> Result<Input, Never> {
  Ok(match Input::SCHEMA.decode_trimmed(text) {
    Ok(input) => input,
    Err(Unknown::Encoding | Unknown::Value) => FIRST,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Files: Reader>(home: &Path) -> impl Effect<Input, Never, Files> {
  move |files: &mut Files| {
    let Ok(at) = path_in(home);
    let Ok(held) = console_operating_system_atomic_writes::read(&at).run(files);
    let Ok(text) = held.text();

    match text {
      Some(word) => of(&word),
      None => Ok(FIRST),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn remember<Files: FileSystem + Writer>(
  home: &Path,
  on: Input,
) -> impl Effect<(), Unbound, Files> {
  move |files: &mut Files| {
    let Ok(at) = path_in(home);
    let under = at.parent().ok_or(Unbound::Rootless)?;
    let word = Input::SCHEMA
      .encode(&on)
      .map_err(|_unknown| Unbound::NoSuchInput(format!("{on:?}"), at.display().to_string()))?;

    create_folders(under)
      .run(files)
      .map_err(|fault| Unbound::Holding(under.to_path_buf(), fault))?;

    console_operating_system_atomic_writes::whole(&at, word.as_bytes())
      .run(files)
      .map_err(Unbound::Writing)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;
  use std::error::Error;
  use std::io;

  fn scratch(
    test: &str,
  ) -> Result<std::path::PathBuf, console_operating_system_temporary_directories::Unmade> {
    console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(&format!("bindings-{test}")),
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

  struct Observation {
    requested: Option<PathBuf>,
    reply: Result<&'static [u8], io::ErrorKind>,
  }

  impl Reader for Observation {
    fn bytes_up_to(&mut self, at: &Path, limit: u64) -> io::Result<Vec<u8>> {
      self.requested = Some(at.to_owned());
      let bytes = self.reply.map_err(io::Error::from)?;
      let length = u64::try_from(bytes.len()).map_err(|_wide| io::ErrorKind::FileTooLarge)?;
      assert!(length <= limit);
      Ok(bytes.to_vec())
    }
  }

  #[test]
  fn the_supplied_reader_can_report_a_word_absence_or_failure() {
    let home = Path::new("/alternate/home");
    let Ok(at) = path_in(home);

    for (reply, expected) in [
      (Ok(b" keyboard\n".as_slice()), Input::Keyboard),
      (Ok(b"unknown".as_slice()), FIRST),
      (Ok(b"\xff".as_slice()), FIRST),
      (Err(io::ErrorKind::NotFound), FIRST),
      (Err(io::ErrorKind::PermissionDenied), FIRST),
    ] {
      let mut files = Observation {
        requested: None,
        reply,
      };
      let reading = read(home);
      assert_eq!(files.requested, None);
      assert_eq!(reading.run(&mut files), Ok(expected));
      assert_eq!(files.requested.as_deref(), Some(at.as_path()));
    }
  }

  #[test]
  fn a_machine_no_one_has_typed_at_starts_on_the_pad() -> Result<(), Box<dyn Error>> {
    let home = scratch("a_machine_no_one_has_typed_at_starts_on_the_pad")?;

    assert_eq!(LocalFiles::run(read(&home)), Ok(Input::Pad));

    Ok(())
  }

  #[test]
  fn what_was_last_pressed_is_what_it_comes_back_to() -> Result<(), Box<dyn Error>> {
    let home = scratch("what_was_last_pressed_is_what_it_comes_back_to")?;

    LocalFiles::run(remember(&home, Input::Keyboard))?;

    assert_eq!(LocalFiles::run(read(&home)), Ok(Input::Keyboard));

    LocalFiles::run(remember(&home, Input::Pad))?;

    assert_eq!(LocalFiles::run(read(&home)), Ok(Input::Pad));

    Ok(())
  }

  #[test]
  fn the_word_on_the_file_is_the_word_everything_else_spells() -> Result<(), Box<dyn Error>> {
    let home = scratch("the_word_on_the_file_is_the_word_everything_else_spells")?;

    LocalFiles::run(remember(&home, Input::Keyboard))?;

    let Ok(at) = path_in(&home);
    let text = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(&at))?;

    assert_eq!(text, "keyboard");

    Ok(())
  }
}
