//! Process operations on hosts where the system resolves executable names.
use super::{
  Child, Command, ExitStatus, LaunchResolution, Never, Output, PathBuf, PrivateLine, Processes,
  io,
};
use std::io::Read;

pub(super) struct Local;

impl Processes for Local {
  const RESOLUTION: LaunchResolution = LaunchResolution::System;

  fn wait(command: &mut Command) -> io::Result<ExitStatus> {
    command.status()
  }

  fn capture(command: &mut Command) -> io::Result<Output> {
    command.output()
  }

  fn wait_child(child: &mut Child) -> io::Result<ExitStatus> {
    child.wait()
  }

  fn collect_child(child: Child) -> io::Result<Output> {
    child.wait_with_output()
  }

  fn search_path() -> Result<Vec<PathBuf>, Never> {
    Ok(Vec::new())
  }

  fn executable(_metadata: &std::fs::Metadata) -> io::Result<()> {
    Ok(())
  }

  fn replace(_command: &mut Command) -> io::Result<Never> {
    Err(io::ErrorKind::Unsupported.into())
  }

  fn private_line(input: io::StdinLock<'_>) -> io::Result<PrivateLine> {
    let mut bytes = input.bytes();
    PrivateLine::read(move || bytes.next().transpose())
  }
}
