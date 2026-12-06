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

use console_core_atomic_writes::LocalFiles;
use console_core_places::LocalPlaces;
use console_defaults::LocalDefaults;
use console_input_alphabets::wearing;
use console_input_language::{COMMAND, LocalLanguage, Switch, along, at, layouts, reload_screen};

fn main() -> std::process::ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let switch =
    match console_core_arguments::read(&COMMAND, &words).and_then(|line| Switch::of(&line)) {
      Ok(switch) => switch,
      Err(refusal) => {
        let Ok(code) = refusal.print();

        return std::process::ExitCode::from(code);
      }
    };

  let keyboards = match console_compositor::LocalCompositor::run(console_compositor::ask(
    console_compositor::Devices,
  )) {
    Ok(keyboards) => keyboards,
    Err(fault) => {
      eprintln!("language-switch: {fault}");
      return std::process::ExitCode::FAILURE;
    }
  };
  let Ok(walk) = LocalDefaults::run(console_input_alphabets::current());
  let Ok(said) = layouts(&walk);
  let Ok(found_home) = LocalPlaces::run(console_core_places::home());

  let home = match found_home {
    Some(directory) => directory,
    None => {
      eprintln!("language-switch: no one's home is known, so nothing can be remembered");
      return std::process::ExitCode::FAILURE;
    }
  };

  let Ok(every) = LocalFiles::run(wearing::every(&home));

  for keyboard in &keyboards {
    let Ok(worn) = wearing::among(&every, &keyboard.name, &walk);

    let Ok(wants) = match switch {
      Switch::Settle => Ok(worn),
      Switch::Along(way) => along(&walk, worn, way),
    };

    let Ok(told) = console_compositor::LocalCompositor::run(console_compositor::set_layouts(
      &keyboard.name,
      console_compositor::Layouts(&said),
    ));

    match told {
      console_compositor::DispatchResult::Success => {}
      console_compositor::DispatchResult::Failure(why) => {
        eprintln!(
          "language-switch: {} would not take {said:?}: {why}",
          keyboard.name
        );
        continue;
      }
    }

    let Ok(which) = at(&walk, wants);
    let Ok(switched) = console_compositor::LocalCompositor::run(
      console_compositor::switch_layout(&keyboard.name, which),
    );

    match switched {
      console_compositor::DispatchResult::Success => {}
      console_compositor::DispatchResult::Failure(why) => {
        eprintln!(
          "language-switch: {} would not wear {}: {why}",
          keyboard.name, wants.key
        );
        continue;
      }
    }

    match LocalFiles::run(wearing::remember(&home, &keyboard.name, wants)) {
      Ok(()) => {}
      Err(fault) => eprintln!("language-switch: {fault}"),
    }

    match keyboard.leading {
      console_compositor::Leading::No => {}
      console_compositor::Leading::Yes => {
        match LocalFiles::run(wearing::remember(&home, wearing::SCREEN, wants)) {
          Ok(()) => {}
          Err(fault) => eprintln!("language-switch: {fault}"),
        }
      }
    }

    println!("{} is typing {}", keyboard.name, wants.says);
  }

  let Ok(()) = LocalLanguage::run(reload_screen());

  match keyboards.as_slice() {
    [] => eprintln!("language-switch: the compositor lists no keyboard at all"),
    [_first, ..] => {}
  }

  std::process::ExitCode::SUCCESS
}
