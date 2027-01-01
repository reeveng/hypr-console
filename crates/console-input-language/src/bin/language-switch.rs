//! Step every keyboard along to another alphabet.
//!
//! ```text
//! language-switch            the next alphabet, on every keyboard
//! language-switch --back     the one before it instead
//! language-switch --settle   put each one back on what it was last switched to
//! ```
//!
//! The setting is asked first either way, so a keyboard is offered whatever
//! this machine is set to type at the moment someone reaches for the key
//! rather than whatever it was set to when the session started. That is one
//! `hyprctl keyword` per keyboard and it happens on a keypress, which is
//! cheaper than the alternative: a daemon watching the setting so it could
//! push the list the moment it changed, for a list that changes twice a year.
//!
//! Every keyboard, rather than the one in front. The compositor has no notion
//! of which board someone's hands are on, and a person with two of them who
//! pressed the key on one would be as surprised by the other staying behind as
//! by it coming along -- but only one of those two can be undone by pressing
//! the key again. What each keeps is still its own: they are stepped from
//! wherever each of them was, so two boards on different alphabets stay a step
//! apart.
//!
//! ## The keyboard on the screen comes along
//!
//! It is the one board that cannot be stepped from here -- it wears an
//! arrangement of its own rather than an xkb layout, and nothing in this
//! workspace may link it -- so what it is left wearing is written down for it,
//! under `wearing::SCREEN`, whenever the board the compositor calls the main
//! one moves. The keyboard reads that and follows.
//!
//! One way round, and only from the leading board. Someone typing Thai on the
//! keys in front of them and then reaching for the screen expects the screen to
//! be typing Thai: the two boards are one pair of hands, and a keyboard that
//! came up in the alphabet before the last one someone chose is the confusing
//! half of keeping a habit per board. What a second board is wearing is still
//! its own, because only one of them can be the one being typed on.

use console_compositor::{
  Devices, DispatchResult, Effect, Keyboard, Layouts, Leading, LocalCompositor, ask, set_layouts,
  switch_layout,
};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_device_preferences::LocalDefaults;
use console_input_alphabets::Alphabet;
use console_input_alphabets::wearing;
use console_input_language::{COMMAND, LocalLanguage, Switch, along, at, layouts, reload_screen};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let switch =
    match console_core_arguments::read(&COMMAND, &words).and_then(|line| Switch::of(&line)) {
      Ok(switch) => switch,
      Err(refusal) => {
        let Ok(code) = refusal.print();

        return ExitCode::from(code);
      }
    };

  let keyboards = match LocalCompositor::run(ask(Devices)) {
    Ok(keyboards) => keyboards,
    Err(fault) => {
      eprintln!("language-switch: {fault}");
      return ExitCode::FAILURE;
    }
  };

  let Ok(result) = switch_all(switch, &keyboards);
  result
}

fn switch_all(switch: Switch, keyboards: &[Keyboard]) -> Result<ExitCode, Never> {
  let Ok(walk) = LocalDefaults::run(console_input_alphabets::current());
  let Ok(said) = layouts(&walk);
  let Ok(found_home) = LocalPlaces::run(console_device_locations::home());

  let home = match found_home {
    Some(directory) => directory,
    None => {
      eprintln!("language-switch: no one's home is known, so nothing can be remembered");
      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(previous) = LocalFiles::run(wearing::every(&home));
  let cycle = Cycle {
    walk,
    said,
    switch,
    previous,
  };

  for keyboard in keyboards {
    let Ok(()) = cycle.change(keyboard, &home);
  }

  let Ok(()) = LocalLanguage::run(reload_screen());

  match keyboards {
    [] => eprintln!("language-switch: the compositor lists no keyboard at all"),
    [_first, ..] => {}
  }

  Ok(ExitCode::SUCCESS)
}

struct Cycle {
  walk: Vec<&'static Alphabet>,
  said: String,
  switch: Switch,
  previous: BTreeMap<String, String>,
}

enum Refused {
  Layouts(String),
  Switch(String),
}

impl Cycle {
  fn requested(&self, name: &str) -> Result<&'static Alphabet, Never> {
    let Ok(worn) = wearing::among(&self.previous, name, &self.walk);

    match self.switch {
      Switch::Settle => Ok(worn),
      Switch::Along(way) => along(&self.walk, worn, way),
    }
  }

  #[must_use]
  fn apply<'a, Connection: console_compositor::socket::Connection>(
    &'a self,
    name: &'a str,
    wants: &'a Alphabet,
  ) -> impl Effect<(), Refused, Connection> + 'a {
    move |connection: &mut Connection| {
      let Ok(told) = set_layouts(name, Layouts(&self.said)).run(connection);

      match told {
        DispatchResult::Success => {}
        DispatchResult::Failure(why) => return Err(Refused::Layouts(why)),
      }

      let Ok(which) = at(&self.walk, wants);
      let Ok(switched) = switch_layout(name, which).run(connection);

      match switched {
        DispatchResult::Success => Ok(()),
        DispatchResult::Failure(why) => Err(Refused::Switch(why)),
      }
    }
  }

  fn change(&self, keyboard: &Keyboard, home: &Path) -> Result<(), Never> {
    let name = &keyboard.name;
    let Ok(wants) = self.requested(name);

    match LocalCompositor::run(self.apply(name, wants)) {
      Ok(()) => {
        let Ok(()) = remember(home, name, wants);

        match keyboard.leading {
          Leading::No => {}
          Leading::Yes => {
            let Ok(()) = remember(home, wearing::SCREEN, wants);
          }
        }

        println!("{name} is typing {}", wants.says);
      }
      Err(Refused::Layouts(why)) => eprintln!(
        "language-switch: {name} would not take {:?}: {why}",
        self.said
      ),
      Err(Refused::Switch(why)) => eprintln!(
        "language-switch: {name} would not wear {}: {why}",
        wants.key
      ),
    }

    Ok(())
  }
}

fn remember(home: &Path, name: &str, wants: &Alphabet) -> Result<(), Never> {
  match LocalFiles::run(wearing::remember(home, name, wants)) {
    Ok(()) => {}
    Err(fault) => eprintln!("language-switch: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_walking::Step;

  #[test]
  fn settling_and_stepping_use_each_keyboards_own_saved_position() {
    let Ok(walk) = console_input_alphabets::read("latin,greek,thai");
    let Ok(said) = layouts(&walk);
    let Ok(previous) = wearing::of("desk = greek\nsecond = thai\n");
    let mut cycle = Cycle {
      walk,
      said,
      switch: Switch::Settle,
      previous,
    };
    let Ok(settled) = cycle.requested("desk");
    assert_eq!(settled.key, "greek");
    cycle.switch = Switch::Along(Step::Forward);
    let Ok(desk) = cycle.requested("desk");
    let Ok(second) = cycle.requested("second");
    assert_eq!(desk.key, "thai");
    assert_eq!(second.key, "latin");
    cycle.switch = Switch::Along(Step::Back);
    let Ok(new) = cycle.requested("new");
    assert_eq!(new.key, "thai");
  }
}
