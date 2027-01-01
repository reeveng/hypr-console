//! What a keyboard someone plugged in is set to type.
//!
//! The keyboard drawn on the screen wears an arrangement and switches it
//! itself, because the keys are its own. A keyboard on a desk wears an xkb
//! layout and cannot: the compositor decides what its keys produce, so the
//! switch has to be asked for. Both walk the same list -- the alphabets this
//! machine is set to type -- and both remember per board, which is
//! `console_input_alphabets::wearing`.
//!
//! Settings applies a layout directly to the compositor and wakes the
//! on-screen keyboard once the choice is saved. `language-switch` also uses
//! the layout list and the order in which it cycles.
//!
//! Both ways round, because a walk of three is a walk someone overshoots. The
//! keyboard on the screen has had two shoulders for it since it had a walk at
//! all -- L1 back, R1 on -- and a keyboard on a desk that could only go
//! forward made the way back a matter of how many alphabets this machine is
//! set to type. One step either way is a step, and going round twice to
//! undo one is not.
//!
//! ## Why the list is pushed rather than written
//!
//! `kb_layout` in the compositor's own file is one word, and it was `us`. A
//! list written there would be one more place saying what this machine types,
//! against the setting that already says it -- and it would be wrong for
//! everyone who changed the setting, which is the whole reason the setting
//! exists. So the list is set from the alphabets every time, and the file
//! keeps the one layout that is right before anything of ours has run.

use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Reason, Takes, ValidationError,
};
use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_device_locations::LocalPlaces;
use console_core_walking::{Ring, Step};
use console_device_preferences::LocalDefaults;
use console_input_alphabets::{Alphabet, keyboard_socket, wearing};
use std::path::{Path, PathBuf};

pub trait LanguageServices {
  fn home(&mut self) -> Result<Option<PathBuf>, Never>;

  fn active(&mut self, home: &Path) -> Result<&'static Alphabet, Never>;

  fn select(&mut self, home: &Path, alphabet: &Alphabet) -> Result<(), wearing::Unselected>;

  fn reload(&mut self) -> std::io::Result<()>;
}

pub struct LocalLanguage;

impl LocalLanguage {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl LanguageServices for LocalLanguage {
  fn home(&mut self) -> Result<Option<PathBuf>, Never> {
    LocalPlaces::run(console_device_locations::home())
  }

  fn active(&mut self, home: &Path) -> Result<&'static Alphabet, Never> {
    LocalFiles::run(wearing::read(home, wearing::SCREEN, &mut LocalDefaults))
  }

  fn select(&mut self, home: &Path, alphabet: &Alphabet) -> Result<(), wearing::Unselected> {
    LocalFiles::run(wearing::select(home, alphabet, |devices| {
      let Ok(applied) = console_compositor::LocalCompositor::run(
        console_compositor::set_default_layout(alphabet.xkb, devices),
      );

      match applied {
        console_compositor::DispatchResult::Success => Ok(()),
        console_compositor::DispatchResult::Failure(why) => Err(why),
      }
    }))
  }

  fn reload(&mut self) -> std::io::Result<()> {
    keyboard_socket::LocalKeyboardSocket::run(keyboard_socket::reload())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn active<Dependency: LanguageServices>() -> impl Effect<&'static Alphabet, Never, Dependency>
{
  |services: &mut Dependency| {
    let Ok(home) = services.home();

    match home {
      Some(directory) => services.active(&directory),
      None => console_input_alphabets::latin(),
    }
  }
}

#[derive(Debug)]
pub enum SelectError {
  MissingHome,
  Layout(wearing::Unselected),
}

impl std::fmt::Display for SelectError {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::MissingHome => out.write_str("No home directory for keyboard settings"),
      Self::Layout(fault) => write!(out, "{fault}"),
    }
  }
}

impl std::error::Error for SelectError {}

#[must_use = "this effect does nothing until it is run"]
pub fn select<Dependency: LanguageServices>(
  alphabet: &Alphabet,
) -> impl Effect<(), SelectError, Dependency> {
  move |services: &mut Dependency| {
    let Ok(home) = services.home();
    let directory = home.ok_or(SelectError::MissingHome)?;
    services
      .select(&directory, alphabet)
      .map_err(SelectError::Layout)?;

    let Ok(()) = reload_screen().run(services);

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn reload_screen<Dependency: LanguageServices>() -> impl Effect<(), Never, Dependency> {
  |services: &mut Dependency| match services.reload() {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("could not refresh the on-screen keyboard: {fault}");

        Ok(())
      }
    },
  }
}

pub const NAMED: &str = "language-switch";

pub const SETTLE: Flag = Flag {
  spelling: "--settle",
  takes: Takes::None,
  about: "put each keyboard back on what it was last switched to",
};

pub const BACK: Flag = Flag {
  spelling: "--back",
  takes: Takes::None,
  about: "the alphabet before this one instead of the next",
};

pub const COMMAND: Command = Command {
  name: NAMED,
  about: "step every keyboard along to the next alphabet",
  flags: &[BACK, SETTLE],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
  Along(Step),
  Settle,
}

impl Switch {
  pub fn of(line: &CommandLine<NoSubcommand>) -> Result<Switch, ValidationError> {
    let Ok(back) = line.presence(BACK);
    let Ok(settle) = line.presence(SETTLE);

    match (back, settle) {
      (Presence::Absent, Presence::Absent) => Ok(Switch::Along(Step::Forward)),
      (Presence::Present, Presence::Absent) => Ok(Switch::Along(Step::Back)),
      (Presence::Absent, Presence::Present) => Ok(Switch::Settle),
      (Presence::Present, Presence::Present) => {
        let Ok(refusal) = line.refusal(Reason::ExtraArgument(SETTLE.spelling.to_string()));

        Err(refusal)
      }
    }
  }
}

pub fn layouts(walk: &[&'static Alphabet]) -> Result<String, Never> {
  let said: Vec<&str> = walk.iter().map(|alphabet| alphabet.xkb).collect();

  match said.as_slice() {
    [] => {
      let Ok(latin) = console_input_alphabets::latin();

      Ok(latin.xkb.to_string())
    }
    [_first, ..] => Ok(said.join(",")),
  }
}

pub fn at(walk: &[&'static Alphabet], alphabet: &Alphabet) -> Result<u32, Never> {
  let Ok(position) = console_input_alphabets::position(walk, alphabet.key);

  match position {
    Some(at) => console_core_number_conversion::fitted(at),
    None => Ok(THE_FIRST_ONE),
  }
}

const THE_FIRST_ONE: u32 = 0;

pub fn along(
  walk: &[&'static Alphabet],
  alphabet: &Alphabet,
  step: Step,
) -> Result<&'static Alphabet, Never> {
  let Ok(round) = Ring::of(walk);

  let ring = match round {
    Some(ring) => ring,
    None => return console_input_alphabets::latin(),
  };

  let Ok(now) = at(walk, alphabet);
  let Ok(next) = ring.step(now, step);
  let Ok(next_2) = index(next);

  match walk.get(next_2) {
    Some(alphabet_2) => Ok(alphabet_2),
    None => console_input_alphabets::latin(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn one(key: &str) -> Result<&'static Alphabet, Box<dyn Error>> {
    let Ok(one) = console_input_alphabets::one(key);

    one.ok_or_else(|| Box::from(format!("{key} is not an alphabet")))
  }

  #[test]
  fn the_list_a_compositor_is_told_is_the_alphabets_in_the_order_they_are_walked() {
    let Ok(walk) = console_input_alphabets::read("greek,thai");
    let Ok(said) = layouts(&walk);

    assert_eq!(said, "us,gr,th");
  }

  #[test]
  fn a_machine_that_types_nothing_still_types_english() {
    let Ok(said) = layouts(&[]);

    assert_eq!(said, "us");
  }

  #[test]
  fn the_next_one_comes_after_and_the_last_one_comes_round() -> Result<(), Box<dyn Error>> {
    let Ok(walk) = console_input_alphabets::read("greek,thai");

    for (start, expected) in [("latin", "greek"), ("greek", "thai"), ("thai", "latin")] {
      let alphabet = one(start)?;
      let Ok(found) = along(&walk, alphabet, Step::Forward);

      assert_eq!(found.key, expected);
    }

    Ok(())
  }

  #[test]
  fn the_one_before_comes_back_and_the_first_one_comes_round() -> Result<(), Box<dyn Error>> {
    let Ok(walk) = console_input_alphabets::read("greek,thai");

    for (start, expected) in [("thai", "greek"), ("greek", "latin"), ("latin", "thai")] {
      let alphabet = one(start)?;
      let Ok(found) = along(&walk, alphabet, Step::Back);

      assert_eq!(found.key, expected);
    }

    Ok(())
  }

  #[test]
  fn a_step_each_way_is_where_it_started() {
    let Ok(walk) = console_input_alphabets::read("greek,thai");

    for alphabet in &walk {
      let Ok(on) = along(&walk, alphabet, Step::Forward);
      let Ok(back) = along(&walk, on, Step::Back);

      assert_eq!(
        back.key, alphabet.key,
        "{} does not come back",
        alphabet.key
      );
    }
  }

  #[test]
  fn an_alphabet_this_machine_no_longer_types_steps_on_from_the_front()
  -> Result<(), Box<dyn Error>> {
    let Ok(walk) = console_input_alphabets::read("thai");
    let alphabet = one("greek")?;
    let Ok(found) = along(&walk, alphabet, Step::Forward);

    assert_eq!(
      found.key, "thai",
      "greek is not in the walk, so where it sits is the front and the next is the second"
    );

    Ok(())
  }

  #[test]
  fn where_an_alphabet_sits_is_what_the_compositor_is_handed() -> Result<(), Box<dyn Error>> {
    let Ok(walk) = console_input_alphabets::read("greek,thai");

    for (name, position) in [("latin", 0), ("greek", 1), ("thai", 2)] {
      let alphabet = one(name)?;

      assert_eq!(at(&walk, alphabet), Ok(position));
    }

    Ok(())
  }

  #[test]
  fn a_list_with_one_thing_in_it_stays_where_it_is() -> Result<(), Box<dyn Error>> {
    let Ok(walk) = console_input_alphabets::read("");
    let alphabet = one("latin")?;

    for step in [Step::Forward, Step::Back] {
      let Ok(found) = along(&walk, alphabet, step);

      assert_eq!(found.key, "latin");
    }

    Ok(())
  }

  #[test]
  fn nothing_steps_forward_back_steps_back_settle_settles_and_both_are_refused() {
    let switched = |words: &[&str]| {
      console_core_arguments::read(&COMMAND, words)
        .and_then(|line| Switch::of(&line))
        .map_err(|refusal| refusal.reason)
    };

    assert_eq!(switched(&[]), Ok(Switch::Along(Step::Forward)));
    assert_eq!(switched(&[BACK.spelling]), Ok(Switch::Along(Step::Back)));
    assert_eq!(switched(&[SETTLE.spelling]), Ok(Switch::Settle));
    assert_eq!(
      switched(&[BACK.spelling, SETTLE.spelling]),
      Err(Reason::ExtraArgument(SETTLE.spelling.to_string()))
    );
    assert_eq!(
      switched(&["--forward"]),
      Err(Reason::NoSuchFlag("--forward".to_string()))
    );
  }
}
