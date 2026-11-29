//! The calculator, asked for. What it draws and why is
//! `console_application_calculator::card`'s own head.

use std::process::ExitCode;

#[cfg(target_os = "linux")]
use console_application_calculator::configuration::{self, APPLICATION, RECORD};
use console_application_calculator::configuration::{Error, Format, Request};
use console_application_calculator::{COMMAND, card_with_format};
use console_core_arguments::{Command, Flag, Takes, read};
use console_core_never::Never;
use console_panel_user_interface::card::{Card, Panel, opened};

const NUMBER_FORMAT: Flag = Flag {
  spelling: "--number-format",
  takes: Takes::Value("decimal|scientific"),
  about: "save the number format for future Calculator sessions",
};
const INVOCATION: Command = Command {
  flags: &[NUMBER_FORMAT],
  ..COMMAND
};

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();
  let command = read(&INVOCATION, &asked).and_then(|line| line.parsed::<Format>(NUMBER_FORMAT));

  match command {
    Ok(Some(format)) => {
      return match settings(Request::Set(format)) {
        Ok(_) => ExitCode::SUCCESS,
        Err(fault) => {
          eprintln!("Calculator could not save its number format: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    Ok(None) => {}
    Err(refusal) => {
      let Ok(code) = refusal.print();
      return ExitCode::from(code);
    }
  }

  let Ok(code) = opened(
    &asked,
    Panel {
      who: console_application_calculator::WHO,
      command: COMMAND,
      door: console_application_calculator::door,
      card,
    },
  );

  code
}

#[cfg(target_os = "linux")]
fn settings(request: Request) -> Result<Format, Error> {
  use console_operating_system_linux::configuration::{RecordLocation, for_user};

  let mut file = for_user(RecordLocation {
    application: APPLICATION,
    record: RECORD,
  })?;
  configuration::run(&mut file, request)
}

#[cfg(not(target_os = "linux"))]
fn settings(_request: Request) -> Result<Format, Error> {
  Err(Error::Unavailable)
}

fn card(_asked: &[String]) -> Result<Card, Never> {
  let format = match settings(Request::Open) {
    Ok(format) => format,
    Err(fault) => {
      eprintln!("Calculator could not load its number format: {fault}");
      Format::default()
    }
  };

  card_with_format(format)
}
