//! Hand the session's environment to systemd, then start the desktop.
//!
//! Run by the compositor, once, as it comes up.
//!
//! The radio is put back last, after the desktop has been asked for, because
//! powering an adapter that Steam turned off is the better part of two seconds
//! and none of it is anything someone is waiting to see.

use console_device_external_programs::Effect;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_session::{
  LocalSessionCommands, radio, run_each, startup_commands, switching_compositor,
};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

#[path = "session-start/desktop.rs"]
mod desktop;
#[path = "session-start/portable.rs"]
mod portable;
#[path = "session-start/rust_compositor.rs"]
mod rust_compositor;

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let Ok(exit) = chosen(&arguments);

  exit
}

fn chosen(arguments: &[OsString]) -> Result<ExitCode, Never> {
  match arguments.split_first() {
    Some((first, rest)) => named(first, rest, arguments),
    None => legacy_startup(),
  }
}

fn named(first: &OsString, rest: &[OsString], arguments: &[OsString]) -> Result<ExitCode, Never> {
  match first.to_str() {
    Some(name) => dispatch(name, rest, arguments),
    None => Ok(ExitCode::from(2)),
  }
}

fn dispatch(name: &str, rest: &[OsString], arguments: &[OsString]) -> Result<ExitCode, Never> {
  match (name, rest) {
    ("--export-setup", options) => report(portable::Setup::Export.run(options)),
    ("--check-setup", options) => report(portable::Setup::Check.run(options)),
    ("--import-setup", options) => report(portable::Setup::Import.run(options)),
    ("--import-os", [file]) => report(portable::stage(std::path::Path::new(file))),
    ("--export-os", [file]) => report(portable::export(std::path::Path::new(file))),
    ("--migrate-defaults", []) => migrate_defaults(),
    ("--desktop", options) => report(desktop::start(options).run(&mut LocalPlaces)),
    (switching_compositor::REQUEST, []) => report(
      switching_compositor::request()
        .run(&mut (
          LocalPlaces,
          console_operating_system::unix_stream::LocalSocket,
        ))
        .map_err(Into::into),
    ),
    (_, _) => report(rust_compositor::start(arguments)),
  }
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
fn migrate_defaults() -> Result<ExitCode, Never> {
  let Ok(folder) = LocalPlaces::run(console_device_locations::Base::Configuration.ours());
  let directory = match folder {
    Some(directory) => directory,
    None => return Ok(ExitCode::SUCCESS),
  };
  let migration = console_device_preferences::input::DESKTOP.migrate(&directory);

  Ok(match console_device_preferences::LocalDefaults::run(migration) {
    Ok(_) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("session-start: importing preferences: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[must_use]
fn legacy_startup() -> Result<ExitCode, Never> {
  let Ok(_reported) = migrate_defaults();

  match console_operating_system_palette::wear::here() {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("session-start: wearing the theme: {fault}");
    }
  }

  let Ok(starting) = startup_commands();
  let Ok(()) = LocalSessionCommands::run(run_each("starting", &starting));
  let Ok(()) = putting_back();

  Ok(ExitCode::SUCCESS)
}

fn putting_back() -> Result<(), Never> {
  let Ok(runtime) = LocalPlaces::run(console_device_locations::application_runtime());

  match runtime {
    Some(path) => restore_radio(path),
    None => Ok(()),
  }
}

fn restore_radio(runtime: PathBuf) -> Result<(), Never> {
  match radio::LocalFiles::run(radio::load_saved(&runtime)) {
    Ok(saved) => loaded(runtime, saved),
    Err(fault) => {
      eprintln!("session-start: {fault}");

      Ok(())
    }
  }
}

fn loaded(runtime: PathBuf, saved: Option<radio::Radio>) -> Result<(), Never> {
  match saved {
    Some(before) => asked_radio(runtime, before),
    None => Ok(()),
  }
}

fn asked_radio(runtime: PathBuf, before: radio::Radio) -> Result<(), Never> {
  match radio::query_radio().run(&mut radio::LocalBus) {
    Ok(asked) => owed_power(runtime, before, asked),
    Err(fault) => {
      eprintln!("session-start: {fault}");

      Ok(())
    }
  }
}

fn owed_power(runtime: PathBuf, before: radio::Radio, asked: radio::Radio) -> Result<(), Never> {
  let Ok(owed) = radio::putting_back(Some(before), asked);

  match owed {
    Some(power) => {
      let powered = radio::power_radio(power).run(&mut radio::LocalBus);

      let Ok(()) = report_power(powered);

      forgotten(&runtime)
    }
    None => forgotten(&runtime),
  }
}

fn report_power(powered: Result<(), radio::Unkept>) -> Result<(), Never> {
  match powered {
    Ok(()) => {}
    Err(fault) => eprintln!("session-start: {fault}"),
  }

  Ok(())
}

fn forgotten(runtime: &std::path::Path) -> Result<(), Never> {
  match radio::LocalFiles::run(radio::forget(runtime)) {
    Ok(()) => {}
    Err(fault) => eprintln!("session-start: {fault}"),
  }

  Ok(())
}
