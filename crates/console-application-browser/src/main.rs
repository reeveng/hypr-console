use std::process::ExitCode;

fn main() -> ExitCode {
  let arguments = std::env::args_os().skip(1).collect();
  let Ok(code) = console_application_browser::run(arguments);
  code
}
