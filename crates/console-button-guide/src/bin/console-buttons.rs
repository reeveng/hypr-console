//! What every button does.
//!
//! ```text
//! console-buttons             print the guide
//! console-buttons --identify  press a button and be told which one it is
//! ```
//!
//! On the device the guide is the Buttons panel, `mapping-panel`, which draws
//! these sections after the two where a button is given its job. It was a
//! panel of its own here, the same table read-only one door along from where
//! it was written, and tapping a row in it ran the row's job with the guide
//! still up -- the right paddle's row put away the guide instead of the window.

use console_core_places::LocalPlaces;
use std::io::IsTerminal;
use std::process::ExitCode;

use console_button_guide::guide::{Section, compositor_shortcuts, keyboard_sections, sections};
use console_button_guide::printed::{COLORED, COMMAND, IDENTIFY, KEYBOARD, PLAIN, guide};
use console_core_arguments::Presence;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::Stored;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_input_bindings::moved::{Tasks, path_in};
use console_input_controller::actions::Table;
use console_input_event_devices::{EventType, KeyCode};
use console_input_focus::{CONTROLLER, Claim, DeviceKind, Direction, InputEvent};
use console_input_gamepad::vocabulary::{spoken_for, trigger_spoken};
use console_waiting::clock::{Clock, LiveClock};

fn read(keyboard: Presence) -> Result<Vec<Section>, Never> {
  let Ok(table) = table();

  match keyboard {
    Presence::Present => {
      let Ok(mut configured) = keyboard_sections(&table);
      let Ok(other) = compositor_shortcuts(&table);
      configured.extend(other);
      Ok(configured)
    }
    Presence::Absent => sections(&table),
  }
}

fn table() -> Result<Table, Never> {
  let Ok(home) = LocalPlaces::run(console_core_places::home());

  let at = match home {
    Some(home_2) => {
      let Ok(at) = path_in(&home_2);

      at
    }
    None => return Table::of(&Tasks::default()),
  };

  let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(&at));

  let said = match held {
    Stored::Text(said) => said,
    Stored::Absent => String::new(),

    Stored::Failed(fault) => {
      eprintln!("{}: reading the button table: {fault}", at.display());
      String::new()
    }
  };

  match Tasks::read(&said) {
    Ok(jobs) => Table::of(&jobs),

    Err(fault) => {
      eprintln!("{}: {fault}", at.display());

      Table::of(&Tasks::default())
    }
  }
}

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();
  let line = match console_core_arguments::read(&COMMAND, &asked) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let Ok(identifying) = line.presence(IDENTIFY);
  let Ok(keyboard) = line.presence(KEYBOARD);

  match identifying {
    Presence::Present => match identify() {
      Ok(()) => ExitCode::SUCCESS,
      Err(fault) => {
        eprintln!("console-buttons: {fault}");

        ExitCode::FAILURE
      }
    },
    Presence::Absent => {
      let Ok(read) = read(keyboard);
      let Ok(ink) = ink();
      let Ok(guide) = guide(&read, ink);

      print!("{guide}");

      ExitCode::SUCCESS
    }
  }
}

#[derive(Debug)]
enum Unidentified {
  NoController(String),
}

impl std::fmt::Display for Unidentified {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unidentified::NoController(said) => write!(to, "{said}"),
    }
  }
}

enum Output {
  Terminal,
  Redirected,
}

impl From<bool> for Output {
  fn from(is_terminal: bool) -> Self {
    match is_terminal {
      true => Self::Terminal,
      false => Self::Redirected,
    }
  }
}

fn ink() -> Result<console_button_guide::printed::Ansi, Never> {
  Ok(match Output::from(std::io::stdout().is_terminal()) {
    Output::Terminal => COLORED,
    Output::Redirected => PLAIN,
  })
}

fn identify() -> Result<(), Unidentified> {
  let claim = match Claim::of(&CONTROLLER) {
    Ok(claim) => claim,
    Err(refused) => {
      let Ok(said) = refused.message();

      return Err(Unidentified::NoController(said));
    }
  };

  println!("Press a button. Ctrl-C to stop.\n");
  let Ok(listened) = identify_listened(claim);

  match listened {
    Ok(()) => Ok(()),
    Err(Endless) => Ok(()),
  }
}

fn identify_listened(claim: Claim) -> Result<Result<(), Endless>, Never> {
  let Ok(ink) = ink();
  let Ok(initial_clock) = LiveClock::started();

  Ok(iterate(
    (claim, initial_clock),
    |(mut controller, mut clock)| {
      let Ok(heard) = controller.receive();

      'over_presses: for (which, event) in heard.events {
        let Ok(description) = describe_event(which, event.kind, event.code, event.value);

        let said = match description {
          Some(text) => text,
          None => continue 'over_presses,
        };

        println!("  {}{said}{}", ink.bold, ink.off);
      }

      match heard.unplugged.len() {
        0 => {}
        1.. => {
          eprintln!("console-buttons: the controller was unplugged");

          return Ok(Step::Halt(()));
        }
      }

      let Ok(()) = clock.pause(WAIT);

      Ok(Step::Again((controller, clock)))
    },
  ))
}

fn describe_event(
  which: DeviceKind,
  kind: EventType,
  code: u16,
  value: i32,
) -> Result<Option<String>, Never> {
  let Ok(device) = which.said();

  let Ok(raw) = describe_event_kind(kind, code, value, device);

  let Ok(said) = console_input_focus::translate(which, kind, code, value);

  Ok(match said {
    InputEvent::Pressed {
      button,
      direction: Direction::Down,
    } => {
      let Ok(spoken) = spoken_for(button);

      Some(format!("{spoken}  ({raw})"))
    }
    InputEvent::Trigger {
      trigger,
      direction: Direction::Down,
    } => {
      let Ok(held) = describe_event_for_trigger(trigger);

      Some(format!("{held}  ({raw})"))
    }
    InputEvent::Typed {
      code: key,
      direction: Direction::Down,
    } => {
      let Ok(spoken) = console_input_bindings::keys::key_name(KeyCode(key));

      Some(match spoken {
        Some(word) => format!("{word}  ({raw})"),
        None => format!("a key with no name here  ({raw})"),
      })
    }
    InputEvent::Unnamed {
      code: _,
      direction: Direction::Down,
    } => Some(format!("a button with no name here  ({raw})")),
    InputEvent::Pressed {
      button: _,
      direction: Direction::Up,
    }
    | InputEvent::Trigger {
      trigger: _,
      direction: Direction::Up,
    }
    | InputEvent::Typed {
      code: _,
      direction: Direction::Up,
    }
    | InputEvent::Unnamed {
      code: _,
      direction: Direction::Up,
    }
    | InputEvent::Pulled {
      trigger: _,
      value: _,
    }
    | InputEvent::None => None,
  })
}

fn describe_event_kind(
  kind: EventType,
  code: u16,
  value: i32,
  device: &str,
) -> Result<String, Never> {
  Ok(match kind {
    EventType::KEY => format!("code {code}, {:?}, on the {device}", KeyCode(code)),
    _ => format!("axis {code} at {value}, on the {device}"),
  })
}

fn describe_event_for_trigger(trigger: &str) -> Result<&str, Never> {
  let Ok(trigger_name) = trigger_spoken(trigger);
  Ok(match trigger_name {
    Some(spoken) => spoken,
    None => trigger,
  })
}

const WAIT: console_core_time::Duration = console_core_time::Duration::from_millis(10);
