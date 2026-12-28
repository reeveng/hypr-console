//! Record a systemd user job's invocation and terminal outcome.

use std::io;
use std::process::ExitCode;

use console_core_places::{LocalPlaces, Locations};
use console_operating_system_linux::program_runtime::background_job::{
  ServiceExit, ServiceReport, parse_id, parse_key, queue, record,
};

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args().skip(1).collect();

  match write_report(&arguments, &mut LocalPlaces) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("recording background job outcome: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn write_report(arguments: &[String], environment: &mut impl Locations) -> io::Result<()> {
  let (stage, name, key) = match arguments {
    [stage, name] => (stage, name, None),
    [stage, name, key] => {
      let job = parse_key(key)?;
      (stage, name, Some(job))
    }
    _ => return Err(io::Error::other("a job report needs a stage and job name")),
  };
  let Ok(observed) = environment.variable_text("INVOCATION_ID");
  let invocation = observed.ok_or_else(|| io::Error::other("missing systemd invocation ID"))?;
  let id = parse_id(&invocation)?;
  let report = match (stage.as_str(), key) {
    ("start", None) => ServiceReport::Started,
    ("finish", scheduled) => {
      let Ok(result) = environment.variable_text("SERVICE_RESULT");
      let Ok(code) = environment.variable_text("EXIT_CODE");
      let Ok(status) = environment.variable_text("EXIT_STATUS");
      let Ok(outcome) = write_scheduled(&result, &code, &status);

      match scheduled {
        Some(job) => queue::finished(name, job, id, outcome)?,
        None => {}
      }

      ServiceReport::Exited(outcome)
    }
    _ => return Err(io::Error::other("unknown background job report stage")),
  };

  record(name, id, report)
}

fn write_scheduled(
  result: &Option<String>,
  code: &Option<String>,
  status: &Option<String>,
) -> Result<ServiceExit, console_core_never::Never> {
  Ok(
    match (result.as_deref(), code.as_deref(), status.as_deref()) {
      (Some("success"), Some("exited"), Some("0")) => ServiceExit::Succeeded,
      (Some("success" | "signal"), Some("killed"), Some("TERM" | "KILL" | "INT")) => {
        ServiceExit::Killed
      }
      _ => ServiceExit::Failed,
    },
  )
}
