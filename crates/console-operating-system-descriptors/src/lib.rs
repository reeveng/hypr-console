//! Select the host descriptor operations supported by this target.
#![forbid(unsafe_code)]

use console_core_time::Duration;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoCondition {
  Interrupted,
  WouldBlock,
  Other,
}

impl From<io::ErrorKind> for IoCondition {
  fn from(kind: io::ErrorKind) -> Self {
    match kind {
      io::ErrorKind::Interrupted => Self::Interrupted,
      io::ErrorKind::WouldBlock => Self::WouldBlock,
      _ => Self::Other,
    }
  }
}

pub fn classify_io<T>(attempt: io::Result<T>) -> Result<T, (IoCondition, io::Error)> {
  attempt.map_err(|error| (IoCondition::from(error.kind()), error))
}

#[doc = "Each host supplies owned pipe ends and borrowed subscriptions. Waiting replaces"]
#[doc = "all observations on success and returns interruptions to the deadline owner."]
pub trait Descriptors {
  type Source<'source>;

  fn transfer_pipe(&mut self) -> io::Result<(io::PipeReader, io::PipeWriter)>;

  fn notification_pipe(&mut self) -> io::Result<(io::PipeReader, io::PipeWriter)>;

  fn wait(
    &mut self,
    watched: &mut [Self::Source<'_>],
    timeout: Option<&Duration>,
  ) -> io::Result<u64>;
}

#[cfg(all(target_os = "linux", feature = "packets"))]
pub use console_operating_system_linux_descriptors::packets;
#[cfg(target_os = "linux")]
pub use console_operating_system_linux_descriptors::{
  memory, registrations, restrict_process_dumps,
};
#[cfg(unix)]
pub use console_operating_system_unix_descriptors::{
  Conditions, Inheritance, OpenFileLimit, OriginalMode, Readiness, WatchSource, inheritance,
  limit_open_files, nonblocking, read_available, temporarily_nonblocking, write_available,
};

#[cfg(unix)]
mod local {
  use super::{Descriptors, WatchSource};
  use console_core_time::Duration;
  use std::io;

  pub struct LocalDescriptors;

  impl Descriptors for LocalDescriptors {
    type Source<'source> = WatchSource<'source>;

    fn transfer_pipe(&mut self) -> io::Result<(io::PipeReader, io::PipeWriter)> {
      console_operating_system_unix_descriptors::transfer_pipe()
    }

    fn notification_pipe(&mut self) -> io::Result<(io::PipeReader, io::PipeWriter)> {
      console_operating_system_unix_descriptors::notification_pipe()
    }

    fn wait(
      &mut self,
      watched: &mut [WatchSource<'_>],
      timeout: Option<&Duration>,
    ) -> io::Result<u64> {
      console_operating_system_unix_descriptors::wait_sources(watched, timeout)
    }
  }

  pub fn transfer_pipe() -> io::Result<(io::PipeReader, io::PipeWriter)> {
    LocalDescriptors.transfer_pipe()
  }

  pub fn notification_pipe() -> io::Result<(io::PipeReader, io::PipeWriter)> {
    LocalDescriptors.notification_pipe()
  }

  pub fn wait_sources(
    watched: &mut [WatchSource<'_>],
    timeout: Option<&Duration>,
  ) -> io::Result<u64> {
    LocalDescriptors.wait(watched, timeout)
  }
}

#[cfg(unix)]
pub use local::{LocalDescriptors, notification_pipe, transfer_pipe, wait_sources};

#[cfg(all(test, unix))]
mod tests;
