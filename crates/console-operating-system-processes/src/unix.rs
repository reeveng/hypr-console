//! Unix process deadlines, descriptor input and executable lookup.
use super::{
  Child, Command, Effect, ExitStatus, LaunchResolution, Never, Output, PathBuf, PrivateLine,
  Processes, commands, io,
};
use std::os::fd::AsFd;
use std::os::unix::{fs::PermissionsExt, process::CommandExt};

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
    Ok(vec![PathBuf::from("/bin"), PathBuf::from("/usr/bin")])
  }

  fn executable(metadata: &std::fs::Metadata) -> io::Result<()> {
    match metadata.permissions().mode() & 0o111 {
      0 => Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "file is not executable",
      )),
      _ => Ok(()),
    }
  }

  fn replace(command: &mut Command) -> io::Result<Never> {
    Err(command.exec())
  }

  fn private_line(input: io::StdinLock<'_>) -> io::Result<PrivateLine> {
    PrivateLine::from_descriptor(input.as_fd(), commands::COMMAND_TIMEOUT)
  }
}

impl PrivateLine {
  fn from_descriptor(
    input: std::os::fd::BorrowedFd<'_>,
    patience: console_core_time::Duration,
  ) -> io::Result<Self> {
    use crate::pipe::{LocalPipes, PipeService};
    let Ok(start) = crate::commands::monotonic_now();
    let deadline = start
      .checked_add(patience)
      .ok_or(io::ErrorKind::InvalidInput)?;

    let read_byte = || {
      let Ok(now) = crate::commands::monotonic_now();
      let remaining = deadline
        .checked_duration_since(now)
        .ok_or(io::ErrorKind::TimedOut)?;
      LocalPipes.wait_readable(input, remaining)?;
      let mut byte = [0];
      let count = LocalPipes.read(input, &mut byte)?;
      let [value] = byte;
      Ok((count != 0).then_some(value))
    };
    Self::read(read_byte)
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
    let result = PrivateLine::from_descriptor(reader.as_fd(), Duration::from_millis(20));
    assert!(matches!(result, Err(fault) if fault.kind() == io::ErrorKind::TimedOut));
    Ok(())
  }
}
