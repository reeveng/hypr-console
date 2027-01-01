mod chromium;

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use console_browser_renderer::Effect;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system::program_runtime::background_job::queue::WORKER;

fn main() -> ExitCode {
  let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
  let mode = arguments.first().and_then(|value| value.to_str());

  match (mode, arguments.as_slice()) {
    (Some(WORKER), [_, token]) => match recover(token) {
      Ok(()) => ExitCode::SUCCESS,
      Err(fault) => {
        console_core_logging::warn!("resuming browser download: {fault}");
        ExitCode::FAILURE
      }
    },
    (Some(chromium::POOL_FLAG), [_, profile]) => {
      let Ok(code) = pool(profile);
      code
    }
    _ => ExitCode::FAILURE,
  }
}

fn recover(token: &OsStr) -> io::Result<()> {
  let id = token
    .to_str()
    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
  console_browser_downloads::LocalDownloads::run(chromium::recovery::run(id))
}

fn pool(profile: &OsStr) -> Result<ExitCode, Never> {
  let Ok(diagnostics) = LocalPlaces::run(diagnostics());
  let result =
    chromium::pool_main(PathBuf::from(profile), diagnostics).run(&mut std::io::stdin());

  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::error!("shared Chromium: {fault}");
      ExitCode::FAILURE
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
fn diagnostics<Places: Locations>() -> impl Effect<chromium::Diagnostics, Never, Places> {
  |places: &mut Places| {
    let Ok(flag) = places.variable("CONSOLE_BROWSER_CHECK");
    Ok(chromium::Diagnostics::from(
      flag.is_some_and(|value| value == "1"),
    ))
  }
}
