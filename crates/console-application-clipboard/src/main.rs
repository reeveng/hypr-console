use std::io;
use std::process::ExitCode;

use console_application_clipboard::{
  COMMAND, LocalClipboard, READ_TEXT, WATCH, WHO, card, copy_png, copy_text, door,
  read_system_text, watch,
};
use console_core_internal_programs::{CLIPBOARD_COPY_PNG, CLIPBOARD_COPY_TEXT};
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_state_machine::portable::Effect;
use console_panel_user_interface::card::{Panel, opened};
use console_waiting::clock::SystemMonotonicClock;

const COPY_TEXT: &str = CLIPBOARD_COPY_TEXT.spelling;
const COPY_PNG: &str = CLIPBOARD_COPY_PNG.spelling;

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  match { ::core::primitive::bool::then_some(asked == [READ_TEXT.spelling], ()) } {
    ::core::option::Option::Some(()) => {
      use std::io::Write;
      return match console_wayland::LocalWayland::run(read_system_text(&SystemMonotonicClock)) {
        Ok(Some(text)) => match std::io::stdout().write_all(text.as_bytes()) {
          Ok(()) => ExitCode::SUCCESS,
          Err(fault) => {
            console_core_logging::debug!("writing the active clipboard: {fault}");
            ExitCode::FAILURE
          }
        },
        Ok(None) => ExitCode::FAILURE,
        Err(fault) => {
          console_core_logging::debug!("reading the active clipboard: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    ::core::option::Option::None => {}
  }

  let copying = match asked.as_slice() {
    [flag] => match flag.as_str() {
      COPY_TEXT => Some(LocalClipboard::run(copy_text(std::io::stdin().lock()))),
      COPY_PNG => Some(LocalClipboard::run(copy_png(std::io::stdin().lock()))),
      _ => None,
    },
    [] | [_, _, ..] => None,
  };

  match copying {
    Some(result) => {
      return match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::error!("clipboard copy: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    None => {}
  }

  match (asked == [WATCH.spelling]).then_some(()) {
    ::core::option::Option::Some(()) => {
      return match watch_session() {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::error!("clipboard service: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    ::core::option::Option::None => {}
  }

  let Ok(code) = opened(
    &asked,
    Panel {
      who: WHO,
      command: COMMAND,
      door,
      card,
    },
  );

  code
}

fn watch_session() -> Result<(), Box<dyn std::error::Error>> {
  let seed = session_seed().run(&mut SystemRandomness)?;

  LocalClipboard::run(watch(seed, &SystemMonotonicClock))
}

#[must_use]
fn session_seed<Dependency: Randomness>() -> impl Effect<u64, io::Error, Dependency> {
  |randomness: &mut Dependency| {
    let mut seed = [0; size_of::<u64>()];
    randomness.fill(&mut seed)?;

    Ok(u64::from_le_bytes(seed))
  }
}
