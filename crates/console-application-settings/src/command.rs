//! Shared entry points for the settings commands.

use console_core_arguments::{Command, Subcommand, ValidationError, read_with, run_main};
use console_core_never::Never;
use std::fmt::Display;
use std::process::{ExitCode, Termination};

pub fn arguments(process: impl Iterator<Item = String>) -> Result<Vec<String>, Never> {
  Ok(process.skip(1).collect())
}

pub fn run<T, R: Termination, F: Display>(
  process: impl Iterator<Item = String>,
  command: &Command,
  request: impl FnOnce(&[String]) -> Result<T, ValidationError>,
  carry: impl FnOnce(T) -> Result<R, F>,
) -> Result<ExitCode, Never> {
  let Ok(words) = arguments(process);

  run_main(command, &words, request, carry)
}

pub fn run_action<S: Subcommand>(
  command: &Command,
  words: &[String],
  carry: impl FnOnce(S) -> Result<ExitCode, Never>,
) -> Result<ExitCode, Never> {
  run_main(
    command,
    words,
    |input| {
      let line = read_with::<S, String>(command, input)?;

      line.require_subcommand()
    },
    carry,
  )
}

pub fn run_lines<T, F: Display>(
  process: impl Iterator<Item = String>,
  command: &Command,
  request: impl FnOnce(&[String]) -> Result<T, ValidationError>,
  carry: impl FnOnce(T) -> Result<Vec<String>, F>,
) -> Result<ExitCode, Never> {
  run(process, command, request, |asked| carry(asked).map(Lines))
}

pub struct Lines(pub Vec<String>);

impl Termination for Lines {
  fn report(self) -> ExitCode {
    for line in self.0 {
      println!("{line}");
    }

    ExitCode::SUCCESS
  }
}
