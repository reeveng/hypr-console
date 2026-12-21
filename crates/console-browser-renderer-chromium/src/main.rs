mod chromium;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
  let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();

  match (
    arguments.first().and_then(|mode| mode.to_str()),
    arguments.as_slice(),
  ) {
    (
      Some(console_operating_system_linux::program_runtime::background_job::queue::WORKER),
      [_, token],
    ) => {
      let result = token
        .to_str()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))
        .and_then(|id| {
          console_browser_downloads::LocalDownloads::run(chromium::recovery::run(id))
        });

      match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          console_core_logging::warn!("resuming browser download: {fault}");
          ExitCode::FAILURE
        }
      }
    }
    (_, [mode, profile]) => match Invocation::from(mode == chromium::POOL_FLAG) {
      Invocation::Pool => {
        let Ok(diagnostics) = diagnostics();

        match console_browser_renderer::Effect::run(
          chromium::pool_main(PathBuf::from(profile), diagnostics),
          &mut std::io::stdin(),
        ) {
          Ok(()) => ExitCode::SUCCESS,
          Err(fault) => {
            console_core_logging::error!("shared Chromium: {fault}");
            ExitCode::FAILURE
          }
        }
      }
      Invocation::Unsupported => ExitCode::FAILURE,
    },
    _ => ExitCode::FAILURE,
  }
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "the browser check runner sets CONSOLE_BROWSER_CHECK to retain Chromium stderr only for its diagnostic subprocess"
  )
)]
fn diagnostics() -> Result<chromium::Diagnostics, console_core_never::Never> {
  Ok(match std::env::var_os("CONSOLE_BROWSER_CHECK") {
    Some(value) => chromium::Diagnostics::from(value == "1"),
    None => chromium::Diagnostics::Disabled,
  })
}

enum Invocation {
  Pool,
  Unsupported,
}

impl From<bool> for Invocation {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Pool,
      false => Self::Unsupported,
    }
  }
}
