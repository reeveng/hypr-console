//! Inspect the user's desktop palette or generate the Console repository palette.

use console_core_arguments::{Command, Flag, Operands, Presence, Takes, ValidationError};
use console_operating_system_palette::{GENERATE, Generate, Generation, LocalPalette};
use std::process::ExitCode;

const PREFERRED: Flag = Flag {
  spelling: "--preferred",
  takes: Takes::None,
  about: "print the user's preferred palette as name=hex colors",
};

const CHECK: Flag = Flag {
  spelling: "--check",
  takes: Takes::None,
  about: "check that the generated Console repository palette is up to date",
};

const WITH_GENERATOR: Command = Command {
  name: "console-palette",
  about: "read the user's preferred palette or generate the Console repository palette",
  flags: &[PREFERRED, CHECK],
  operands: Operands::None,
};
const PREFERRED_ONLY: Command = Command {
  name: "console-palette",
  about: "read the user's preferred palette",
  flags: &[PREFERRED],
  operands: Operands::None,
};

enum Request {
  Preferred,
  Generate(Generate, Generation),
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let command = match Presence::from(GENERATE.is_some()) {
    Presence::Present => &WITH_GENERATOR,
    Presence::Absent => &PREFERRED_ONLY,
  };
  let Ok(code) = console_core_arguments::run_main(
    command,
    &words,
    |arguments| request(command, arguments),
    run,
  );
  code
}

fn request(command: &Command, words: &[String]) -> Result<Request, ValidationError> {
  let line = console_core_arguments::read(command, words)?;

  let generate = match GENERATE {
    Some(generator) => generator,
    None => return Ok(Request::Preferred),
  };

  selection(generate, &line)
}

fn selection(
  generate: Generate,
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
) -> Result<Request, ValidationError> {
  let Ok(preferred) = line.presence(PREFERRED);
  let Ok(check) = line.presence(CHECK);

  match (preferred, check) {
    (Presence::Present, Presence::Absent) => Ok(Request::Preferred),
    (Presence::Absent, Presence::Present) => Ok(Request::Generate(generate, Generation::Check)),
    (Presence::Absent, Presence::Absent) => Ok(Request::Generate(generate, Generation::Write)),
    (Presence::Present, Presence::Present) => {
      let Ok(fault) = line.refusal(console_core_arguments::Reason::ExtraArgument(
        CHECK.spelling.to_string(),
      ));
      Err(fault)
    }
  }
}

fn run(request: Request) -> Result<ExitCode, Box<dyn std::error::Error>> {
  match request {
    Request::Preferred => {
      let colors = LocalPalette::run(console_device_palette::preferred())?;

      for (role, color) in colors {
        println!("{role}={color}");
      }

      Ok(ExitCode::SUCCESS)
    }
    Request::Generate(generate, mode) => generate(mode),
  }
}
