//! Hand the session's environment to systemd, then start the desktop.
//!
//! Run by the compositor, once, as it comes up.
//!
//! The radio is put back last, after the desktop has been asked for, because
//! powering an adapter that Steam turned off is the better part of two seconds
//! and none of it is anything someone is waiting to see.

use console_core_external_programs::Effect;
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_session::{
  LocalSessionCommands, radio, run_each, startup_commands, switching_compositor,
};
use std::process::ExitCode;

#[path = "session-start/desktop.rs"]
mod desktop;
#[path = "session-start/rust_compositor.rs"]
mod rust_compositor;

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();

  let Ok(exit) = match arguments
    .split_first()
    .and_then(|(first, rest)| first.to_str().map(|name| (name, rest)))
  {
    Some(("--desktop", options)) => report(desktop::start(options).run(&mut LocalPlaces)),
    Some((switching_compositor::REQUEST, [])) => report(
      switching_compositor::request()
        .run(&mut (
          LocalPlaces,
          console_operating_system_linux::unix_stream::LocalSocket,
        ))
        .map_err(Into::into),
    ),
    Some(_) => report(rust_compositor::start(&arguments)),
    None => match arguments.as_slice() {
      [] => legacy_startup(),
      _invalid => Ok(ExitCode::from(2)),
    },
  };

  exit
}

#[must_use]
fn report(result: Result<(), Box<dyn std::error::Error>>) -> Result<ExitCode, Never> {
  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("session-start: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[must_use]
fn legacy_startup() -> Result<ExitCode, Never> {
  let Ok(starting) = startup_commands();
  let Ok(()) = LocalSessionCommands::run(run_each("starting", &starting));
  let Ok(()) = putting_back();

  Ok(ExitCode::SUCCESS)
}

fn putting_back() -> Result<(), Never> {
  let Ok(runtime) = LocalPlaces::run(console_core_places::application_runtime());

  let runtime_3 = match runtime {
    Some(runtime_2) => runtime_2,
    None => return Ok(()),
  };

  let before = match radio::LocalFiles::run(radio::load_saved(&runtime_3)) {
    Ok(Some(before)) => before,
    Ok(None) => return Ok(()),
    Err(fault) => {
      eprintln!("session-start: {fault}");

      return Ok(());
    }
  };

  let asked = match radio::query_radio().run(&mut radio::LocalBus) {
    Ok(asked) => asked,
    Err(fault) => {
      eprintln!("session-start: {fault}");

      return Ok(());
    }
  };

  let Ok(owed) = radio::putting_back(Some(before), asked);

  match owed {
    Some(power) => match radio::power_radio(power).run(&mut radio::LocalBus) {
      Ok(()) => {}
      Err(fault) => eprintln!("session-start: {fault}"),
    },
    None => {}
  }

  match radio::LocalFiles::run(radio::forget(&runtime_3)) {
    Ok(()) => {}
    Err(fault) => eprintln!("session-start: {fault}"),
  }

  Ok(())
}
