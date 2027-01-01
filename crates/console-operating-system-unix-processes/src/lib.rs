//! Unix executable lookup, replacement, pipes and bounded waits.

#![cfg(unix)]
#![forbid(unsafe_code)]

pub mod pipe;

use console_core_never::Never;
use console_core_time::Duration;
use console_operating_system_descriptors::{
  Conditions, IoCondition, WatchSource, classify_io, wait_sources,
};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use pipe::{LocalPipes, PipeService};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::path::PathBuf;
use std::process::Command;

pub fn search_path() -> Result<Vec<PathBuf>, Never> {
  Ok(vec![PathBuf::from("/bin"), PathBuf::from("/usr/bin")])
}

pub fn executable(metadata: &std::fs::Metadata) -> io::Result<()> {
  match metadata.permissions().mode() & 0o111 {
    0 => Err(io::Error::new(
      io::ErrorKind::PermissionDenied,
      "file is not executable",
    )),
    _ => Ok(()),
  }
}

pub fn replace(command: &mut Command) -> io::Result<Never> {
  Err(command.exec())
}

#[doc = "Retain the input lock and one deadline for the whole line, including partial responses."]
pub fn timed_input(
  input: impl AsFd,
  patience: Duration,
) -> io::Result<impl FnMut() -> io::Result<Option<u8>>> {
  let Ok(start) = SystemMonotonicClock::observe();
  let deadline = start
    .checked_add(patience)
    .ok_or(io::ErrorKind::InvalidInput)?;

  Ok(move || {
    let Ok(now) = SystemMonotonicClock::observe();
    let remaining = deadline
      .checked_duration_since(now)
      .ok_or(io::ErrorKind::TimedOut)?;
    read_byte(input.as_fd(), remaining)
  })
}

fn read_byte(endpoint: BorrowedFd<'_>, remaining: Duration) -> io::Result<Option<u8>> {
  LocalPipes.wait_readable(endpoint, remaining)?;
  let mut byte = [0];
  let count = LocalPipes.read(endpoint, &mut byte)?;
  let [value] = byte;
  Ok(match count {
    0 => None,
    1.. => Some(value),
  })
}

pub enum ExitWatch {
  Descriptor(OwnedFd),
  Polling,
}

pub fn watch_exit(_child: u32) -> io::Result<ExitWatch> {
  Ok(ExitWatch::Polling)
}

impl ExitWatch {
  #[doc = "Return to check status and the original deadline even when a signal interrupts the wait."]
  pub fn wait(&self, remaining: Duration) -> io::Result<()> {
    const EXIT_POLL: Duration = Duration::from_millis(10);
    let (mut descriptor, time) = match self {
      Self::Descriptor(fd) => (
        Some(WatchSource::from((fd, Conditions::READABLE))),
        remaining,
      ),
      Self::Polling => (None, remaining.min(EXIT_POLL)),
    };
    match classify_io(wait_sources(descriptor.as_mut_slice(), Some(&time))) {
      Ok(_) | Err((IoCondition::Interrupted, _)) => Ok(()),
      Err((_, fault)) => Err(fault),
    }
  }
}
