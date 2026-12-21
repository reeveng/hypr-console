//! Poll a caller's descriptors with an optional timeout.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io;

use console_core_effect::portable::Effect;
use console_core_time::Duration;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
  Ready,
  TimedOut,
  Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
  Idle,
  Readable,
  Failed,
}

impl From<PollFlags> for Readiness {
  fn from(flags: PollFlags) -> Self {
    const EMPTY: PollFlags = PollFlags::empty();
    let relevant = flags & (PollFlags::IN | PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL);

    match relevant {
      EMPTY => Self::Idle,
      PollFlags::IN => Self::Readable,
      _failure => Self::Failed,
    }
  }
}

pub trait Polling {
  fn wait(
    &mut self,
    descriptors: &mut [PollFd<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn wait<'descriptor, Dependency: Polling>(
  descriptors: &mut [PollFd<'descriptor>],
  timeout: Option<Duration>,
) -> impl Effect<Wake, io::Error, Dependency> {
  move |polling: &mut Dependency| polling.wait(descriptors, timeout)
}

pub struct LocalPolling;

impl Polling for LocalPolling {
  fn wait(
    &mut self,
    descriptors: &mut [PollFd<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    let deadline = timeout
      .map(Timespec::try_from)
      .transpose()
      .map_err(io::Error::other)?;

    match poll(descriptors, deadline.as_ref()) {
      Ok(0) => Ok(Wake::TimedOut),
      Ok(_descriptors_ready) => Ok(Wake::Ready),
      Err(Errno::INTR) => Ok(Wake::Interrupted),
      Err(fault) => Err(io::Error::from(fault)),
    }
  }
}
