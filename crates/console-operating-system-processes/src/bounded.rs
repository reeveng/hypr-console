//! Bounded host commands and private input.
use super::{
  Child, Command, Effect, ExitStatus, LaunchResolution, Never, Output, PathBuf, PrivateLine,
  Processes, commands, io,
};
use crate::provider;

pub(super) struct Local;

impl Processes for Local {
  const RESOLUTION: LaunchResolution = LaunchResolution::Search;

  fn wait(command: &mut Command) -> io::Result<ExitStatus> {
    commands::command_status(commands::COMMAND_TIMEOUT).run(command)
  }

  fn capture(command: &mut Command) -> io::Result<Output> {
    command.stdin(std::process::Stdio::null());
    commands::capture_command(commands::COMMAND_BUDGET).run(command)
  }

  fn wait_child(child: &mut Child) -> io::Result<ExitStatus> {
    drop(child.stdin.take());
    commands::wait_child(child, commands::COMMAND_TIMEOUT)
  }

  fn collect_child(child: Child) -> io::Result<Output> {
    commands::collect_child(child, commands::COMMAND_BUDGET, &mut commands::IgnoreOutput)
  }

  fn search_path() -> Result<Vec<PathBuf>, Never> {
    provider::search_path()
  }

  fn executable(metadata: &std::fs::Metadata) -> io::Result<()> {
    provider::executable(metadata)
  }

  fn replace(command: &mut Command) -> io::Result<Never> {
    provider::replace(command)
  }

  fn private_line(input: io::StdinLock<'_>) -> io::Result<PrivateLine> {
    let next = provider::timed_input(input, commands::COMMAND_TIMEOUT)?;
    PrivateLine::read(next)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;

  #[test]
  fn a_partial_line_cannot_hold_the_reader_open() -> io::Result<()> {
    use console_core_time::Duration;
    let (reader, mut writer) = io::pipe()?;
    writer.write_all(b"open")?;
    let next = provider::timed_input(reader, Duration::from_millis(20))?;
    let result = PrivateLine::read(next);
    assert_eq!(
      result.map(drop).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::TimedOut)
    );
    Ok(())
  }
}
