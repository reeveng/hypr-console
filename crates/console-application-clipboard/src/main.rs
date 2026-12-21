use std::io;
use std::process::ExitCode;
use std::time::Instant;

use console_application_clipboard::{
  COMMAND, LocalClipboard, READ_TEXT, WATCH, WHO, WatchServices, card, copy_png, copy_text, door,
  read_system_text, watch,
};
use console_core_internal_programs::{CLIPBOARD_COPY_PNG, CLIPBOARD_COPY_TEXT};
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_state_machine::portable::Effect;
use console_core_time::MonotonicClock;
use console_panel_user_interface::card::{Panel, opened};
use console_waiting::clock::SystemMonotonicClock;

const READ: &str = READ_TEXT.spelling;
const WATCH_SESSION: &str = WATCH.spelling;
const COPY_TEXT: &str = CLIPBOARD_COPY_TEXT.spelling;
const COPY_PNG: &str = CLIPBOARD_COPY_PNG.spelling;

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let flag = match asked.as_slice() {
    [single] => Some(single.as_str()),
    [] | [_, _, ..] => None,
  };

  match flag {
    Some(READ) => {
      use std::io::Write;
      return match LocalClipboard::run(read_system_text(&SystemMonotonicClock)) {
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
    Some(_) | None => {}
  }

  let copying = match asked.as_slice() {
    [copy_flag] => match copy_flag.as_str() {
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

  match flag {
    Some(WATCH_SESSION) => {
      let watched = watch_session(&SystemMonotonicClock)
        .run(&mut (SystemRandomness, LocalClipboard::default()));

      return match watched {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::error!("clipboard service: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    Some(_) | None => {}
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

#[must_use = "this effect does nothing until it is run"]
fn watch_session<Random: Randomness, Clipboard: WatchServices>(
  clock: &impl MonotonicClock<Instant = Instant>,
) -> impl Effect<(), Box<dyn std::error::Error>, (Random, Clipboard)> {
  move |(randomness, services): &mut (Random, Clipboard)| {
    let seed = session_seed().run(randomness)?;

    watch(seed, clock).run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn session_seed<Dependency: Randomness>() -> impl Effect<u64, io::Error, Dependency> {
  |randomness: &mut Dependency| {
    let mut seed = [0; size_of::<u64>()];
    randomness.fill(&mut seed)?;

    Ok(u64::from_le_bytes(seed))
  }
}
