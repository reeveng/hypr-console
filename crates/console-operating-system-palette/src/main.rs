//! Inspect the user's desktop palette or generate the Console repository palette.

#[cfg(unix)]
mod configuration;
#[cfg(unix)]
mod generator;
#[cfg(unix)]
mod measure;
#[cfg(unix)]
mod palette;
#[cfg(unix)]
mod region;
#[cfg(unix)]
mod report;
#[cfg(unix)]
mod spend;
#[cfg(unix)]
mod terminal;

#[cfg(unix)]
use console_core_arguments::Presence;
use console_core_arguments::{Command, Flag, Operands, Takes, ValidationError};
use console_operating_system_palette::LocalPalette;
use std::process::ExitCode;

const PREFERRED: Flag = Flag {
  spelling: "--preferred",
  takes: Takes::None,
  about: "print the user's preferred palette as name=hex colors",
};

#[cfg(unix)]
const CHECK: Flag = Flag {
  spelling: "--check",
  takes: Takes::None,
  about: "check that the generated Console repository palette is up to date",
};

const COMMAND: Command = Command {
  name: "console-palette",
  #[cfg(unix)]
  about: "read the user's preferred palette or generate the Console repository palette",
  #[cfg(not(unix))]
  about: "read the user's preferred palette",
  #[cfg(unix)]
  flags: &[PREFERRED, CHECK],
  #[cfg(not(unix))]
  flags: &[PREFERRED],
  operands: Operands::None,
};

enum Request {
  Preferred,
  #[cfg(unix)]
  Generate(generator::Effect),
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = console_core_arguments::run_main(&COMMAND, &words, request, run);
  code
}

#[cfg(unix)]
fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(preferred) = line.presence(PREFERRED);
  let Ok(check) = line.presence(CHECK);

  match (preferred, check) {
    (Presence::Present, Presence::Absent) => Ok(Request::Preferred),
    (Presence::Absent, Presence::Present) => Ok(Request::Generate(generator::Effect::Check)),
    (Presence::Absent, Presence::Absent) => Ok(Request::Generate(generator::Effect::Write)),
    (Presence::Present, Presence::Present) => {
      let Ok(fault) = line.refusal(console_core_arguments::Reason::ExtraArgument(
        CHECK.spelling.to_string(),
      ));
      Err(fault)
    }
  }
}

#[cfg(not(unix))]
fn request(words: &[String]) -> Result<Request, ValidationError> {
  let _line = console_core_arguments::read(&COMMAND, words)?;
  Ok(Request::Preferred)
}

fn run(request: Request) -> Result<ExitCode, Box<dyn std::error::Error>> {
  match request {
    Request::Preferred => {
      let colors = LocalPalette::run(console_palette::preferred())?;

      for (role, color) in colors {
        println!("{role}={color}");
      }

      Ok(ExitCode::SUCCESS)
    }
    #[cfg(unix)]
    Request::Generate(effect) => generator::run(effect).map_err(Into::into),
  }
}
