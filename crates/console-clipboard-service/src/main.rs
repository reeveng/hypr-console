//! Own the Wayland selection, transfer pipes and session history.

mod copying;
mod history;
mod ipc;
mod wayland;

use std::io;
use std::process::ExitCode;
use std::time::Instant;

use console_core_internal_programs::{CLIPBOARD_READ_TEXT, CLIPBOARD_WATCH};
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_state_machine::portable::Effect;
use console_core_time::MonotonicClock;
use console_waiting::clock::SystemMonotonicClock;
use ipc::LocalClipboard;
use wayland::{read_system_text, watch};

const READ: &str = CLIPBOARD_READ_TEXT.spelling;
const WATCH_SESSION: &str = CLIPBOARD_WATCH.spelling;

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let flag = {
    let Ok(selected_asked) = main_asked(&asked);
    selected_asked
  };

  match flag {
    Some(READ) => {
      use std::io::Write;

      match LocalClipboard::run(read_system_text(&SystemMonotonicClock)) {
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
      }
    }
    Some(WATCH_SESSION) => {
      let watched = watch_session(&SystemMonotonicClock)
        .provide_with(LocalClipboard::acquire().map(|clipboard| (SystemRandomness, clipboard)))
        .run(&mut ());

      match watched {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::error!("clipboard service: {fault}");
          ExitCode::FAILURE
        }
      }
    }
    Some(_) | None => ExitCode::FAILURE,
  }
}

fn main_asked(asked: &Vec<String>) -> Result<Option<&str>, console_core_never::Never> {
  Ok(match asked.as_slice() {
    [single] => Some(single.as_str()),
    [] | [_, _, ..] => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
fn watch_session<Random: Randomness<Error = io::Error>>(
  clock: &impl MonotonicClock<Instant = Instant>,
) -> impl Effect<(), Box<dyn std::error::Error>, (Random, LocalClipboard)> {
  move |(randomness, services): &mut (Random, LocalClipboard)| {
    let seed = session_seed().run(randomness)?;

    watch(seed, clock).run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn session_seed<Dependency: Randomness<Error = io::Error>>() -> impl Effect<u64, io::Error, Dependency> {
  |randomness: &mut Dependency| {
    let mut seed = [0; size_of::<u64>()];
    randomness.fill(&mut seed)?;

    Ok(u64::from_le_bytes(seed))
  }
}
