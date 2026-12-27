//! Inspect and prepare the tools for a Console development checkout.

use std::ffi::OsString;
use std::process::ExitCode;

use console_core_never::Never;
use console_package_manager::tools::{LocalTools, Operation, command};

const USAGE: &str = "\
Usage: console-dev-tools [status | install | update [--apply] | run -- COMMAND...]\n\
  status         Show the checkout's requested and installed tool versions\n\
  install        Install the versions recorded in mise.lock\n\
  update         Preview newer versions allowed by mise.toml\n\
  update --apply Record newer versions and checksums in mise.lock\n\
  run -- COMMAND Run with the checkout's installed tool versions on PATH";

enum Request<'a> {
  Help,
  Unsupported,
  Tools(Operation<'a>),
}

fn plain_request<'a>(action: &OsString, rest: &[OsString]) -> Result<Request<'a>, Never> {
  Ok(match (action.to_str(), rest) {
    (Some("help" | "--help" | "-h"), []) => Request::Help,
    (Some("status"), []) => Request::Tools(Operation::Status),
    (Some("install"), []) => Request::Tools(Operation::Install),
    (Some(_) | None, _) => Request::Unsupported,
  })
}

fn update_request(rest: &[OsString]) -> Result<Request<'_>, Never> {
  Ok(match rest {
    [] => Request::Tools(Operation::PreviewUpdate),
    [flag] => match flag.to_str() {
      Some("--apply") => Request::Tools(Operation::UpdateLock),
      Some(_) | None => Request::Unsupported,
    },
    [_, _, ..] => Request::Unsupported,
  })
}

fn run_request<'a>(rest: &'a [OsString]) -> Result<Request<'a>, Never> {
  Ok(match rest {
    [separator, command @ ..] => match (separator.to_str(), command) {
      (Some("--"), [_, ..]) => Request::Tools(Operation::Run(command)),
      (Some(_) | None, _) => Request::Unsupported,
    },
    [] => Request::Unsupported,
  })
}

fn operation<'a>(action: &OsString, rest: &'a [OsString]) -> Result<Request<'a>, Never> {
  match action.to_str() {
    Some("help" | "--help" | "-h" | "status" | "install") => plain_request(action, rest),
    Some("update") => update_request(rest),
    Some("run") => run_request(rest),
    Some(_) | None => Ok(Request::Unsupported),
  }
}

fn request(arguments: &[OsString]) -> Result<Request<'_>, Never> {
  match arguments.split_first() {
    None => Ok(Request::Tools(Operation::Status)),
    Some((action, rest)) => operation(action, rest),
  }
}

fn run(operation: Operation<'_>) -> Result<ExitCode, Box<dyn std::error::Error>> {
  let checkout = console_repository::LocalFiles::run(console_repository::root())?;
  let mut mise = LocalTools::run(command(&checkout, operation))?;
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), &mut mise)?;

  Ok(match status.code() {
    Some(0) => ExitCode::SUCCESS,
    Some(_) | None => ExitCode::FAILURE,
  })
}

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let Ok(requested) = request(&arguments);

  match requested {
    Request::Help => {
      println!("{USAGE}");
      ExitCode::SUCCESS
    }
    Request::Unsupported => {
      eprintln!("{USAGE}");
      ExitCode::from(2)
    }
    Request::Tools(operation) => match run(operation) {
      Ok(exit) => exit,
      Err(fault) => {
        eprintln!("console-dev-tools: {fault}");
        ExitCode::FAILURE
      }
    },
  }
}
