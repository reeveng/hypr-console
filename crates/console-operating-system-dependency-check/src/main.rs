fn main() -> std::process::ExitCode {
  use console_device_external_programs::LocalPrograms;
  use console_operating_system_dependency_check::{Invocation, run};
  use std::io;
  use std::process::ExitCode;

  let Ok(resolution) = console_operating_system_processes::launch_resolution();

  match resolution {
    console_operating_system_processes::LaunchResolution::Search => {}
    console_operating_system_processes::LaunchResolution::System => {
      eprintln!("console-dependencies requires a Unix host");
      return ExitCode::FAILURE;
    }
  }

  let arguments: Vec<_> = std::env::args_os().skip(1).collect();

  match LocalPrograms::run(run(
    Invocation::Standalone,
    &arguments,
    &mut io::stdout().lock(),
    &mut io::stderr().lock(),
  )) {
    Ok(exit) => exit,
    Err(fault) => {
      eprintln!("console-dependencies: {fault}");
      ExitCode::FAILURE
    }
  }
}
