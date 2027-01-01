//! Open a path or URL with the desktop's default application.

use std::process::ExitCode;

use console_device_external_programs::{Effect, replace_process};
use console_device_default_applications::opening;

fn main() -> ExitCode {
  let targets: Vec<_> = std::env::args_os().skip(1).collect();

  match targets.as_slice() {
    [target] => {
      let Ok(mut command) = opening::command(target);
      let Err(fault) = replace_process().run(&mut command);

      eprintln!("console-open: {fault}");
    }
    _ => eprintln!("usage: console-open PATH-OR-URL"),
  }

  ExitCode::FAILURE
}
