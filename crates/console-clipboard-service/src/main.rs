//! Own the Wayland selection, transfer pipes and session history.

mod copying;
mod history;
mod ipc;
mod selection;
mod wayland;

use console_core_never::Never;
use console_operating_system_waiting::clock::Instant;
use std::io::{self, Write};
use std::process::ExitCode;

use console_device_internal_programs::{CLIPBOARD_READ_TEXT, CLIPBOARD_WATCH};
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_state_machine::portable::Effect;
use console_core_time::MonotonicClock;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use ipc::LocalClipboard;
use wayland::{LocalSelection, read_system_text, watch};

const READ: &str = CLIPBOARD_READ_TEXT.spelling;
const WATCH_SESSION: &str = CLIPBOARD_WATCH.spelling;

fn main() -> ExitCode {
  let mut args = std::env::args().skip(1);
  let Ok(exit) = match (args.next().as_deref(), args.next()) {
    (Some(READ), None) => print_selection(),
    (Some(WATCH_SESSION), None) => serve(),
    _ => Ok(ExitCode::FAILURE),
  };
  exit
}

fn print_selection() -> Result<ExitCode, Never> {
  let text = match read_system_text(&SystemMonotonicClock).run(&mut LocalSelection) {
    Ok(Some(text)) => text,
    Ok(None) => return Ok(ExitCode::FAILURE),
    Err(fault) => {
      console_core_logging::debug!("reading the active clipboard: {fault}");
      return Ok(ExitCode::FAILURE);
    }
  };

  Ok(match std::io::stdout().write_all(text.as_bytes()) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::debug!("writing the active clipboard: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn serve() -> Result<ExitCode, Never> {
  let watched = watch_session(&SystemMonotonicClock)
    .provide_with(
      LocalClipboard::acquire().map(|clipboard| (SystemRandomness, (clipboard, LocalSelection))),
    )
    .run(&mut ());

  Ok(match watched {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::error!("clipboard service: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
fn watch_session<Random: Randomness<Error = io::Error>>(
  clock: &impl MonotonicClock<Instant = Instant>,
) -> impl Effect<(), Box<dyn std::error::Error>, (Random, (LocalClipboard, LocalSelection))> {
  move |(randomness, services): &mut (Random, (LocalClipboard, LocalSelection))| {
    let seed = session_seed().run(randomness)?;

    watch(seed, clock).run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn session_seed<Dependency: Randomness<Error = io::Error>>()
-> impl Effect<u64, io::Error, Dependency> {
  |randomness: &mut Dependency| {
    let mut seed = [0; size_of::<u64>()];
    randomness.fill(&mut seed)?;

    Ok(u64::from_le_bytes(seed))
  }
}
