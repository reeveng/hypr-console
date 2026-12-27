//! Unix event sources for hosted drivers. Portable machines receive the resulting
//! messages, never the source handles. A final message can arrive with a close.
//!
//! A poll can report several conditions together, including readable data on hangup.
//!
//! Preserve interruption so the owner can check its cancellation state and
//! recompute the remaining deadline. Common event loops fit on the stack.

#![cfg(unix)]
#![forbid(unsafe_code)]

use console_core_time::Duration;
use rustix::event::{PollFd, PollFlags, Timespec};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoCondition {
  Interrupted,
  WouldBlock,
  Other,
}

impl From<io::ErrorKind> for IoCondition {
  fn from(kind: io::ErrorKind) -> Self {
    match (
      kind == io::ErrorKind::Interrupted,
      kind == io::ErrorKind::WouldBlock,
    ) {
      (true, _) => Self::Interrupted,
      (false, true) => Self::WouldBlock,
      (false, false) => Self::Other,
    }
  }
}

pub fn classify_io<T>(attempt: io::Result<T>) -> Result<T, (IoCondition, io::Error)> {
  attempt.map_err(|error| (IoCondition::from(error.kind()), error))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conditions(PollFlags);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
  Idle,
  Ready(Conditions),
}

impl From<Conditions> for Readiness {
  fn from(observed: Conditions) -> Self {
    match observed.0.bits() {
      0 => Self::Idle,
      _ => Self::Ready(observed),
    }
  }
}

impl Conditions {
  pub const EMPTY: Self = Self(PollFlags::empty());

  pub const READABLE: Self = Self(PollFlags::IN);
  pub const WRITABLE: Self = Self(PollFlags::OUT);
  pub const PRIORITY: Self = Self(PollFlags::PRI);
  pub const CLOSED: Self = Self(PollFlags::HUP);
  #[cfg(target_os = "linux")]
  pub const INPUT_CLOSED: Self = Self(PollFlags::RDHUP);
  pub const FAILED: Self = Self(PollFlags::ERR);
  pub const INVALID: Self = Self(PollFlags::NVAL);

  pub const fn union(self, other: Self) -> Result<Self, console_core_never::Never> {
    Ok(Self(self.0.union(other.0)))
  }
}

impl std::ops::BitOr for Conditions {
  type Output = Self;

  fn bitor(self, other: Self) -> Self {
    Self(self.0 | other.0)
  }
}

impl std::ops::BitAnd for Conditions {
  type Output = Self;

  fn bitand(self, other: Self) -> Self {
    Self(self.0 & other.0)
  }
}

#[derive(Clone, Debug)]
pub struct WatchSource<'a> {
  source: BorrowedFd<'a>,
  interest: Conditions,
  pub observed: Conditions,
}

impl<'a, T: AsFd + ?Sized> From<(&'a T, Conditions)> for WatchSource<'a> {
  fn from((source, interest): (&'a T, Conditions)) -> Self {
    Self::from((source.as_fd(), interest))
  }
}

impl<'a> From<(BorrowedFd<'a>, Conditions)> for WatchSource<'a> {
  fn from((source, interest): (BorrowedFd<'a>, Conditions)) -> Self {
    Self {
      source,
      interest,
      observed: Conditions::EMPTY,
    }
  }
}

impl<'a> From<&WatchSource<'a>> for PollFd<'a> {
  fn from(source: &WatchSource<'a>) -> Self {
    Self::from_borrowed_fd(source.source, source.interest.0)
  }
}

fn poll_sources(
  watched: &mut [WatchSource<'_>],
  subscriptions: &mut [PollFd<'_>],
  deadline: Option<&Timespec>,
) -> io::Result<u64> {
  let Ok(count) = rustix::event::poll(subscriptions, deadline)
    .map(console_core_number_conversion::fixed_index)?;

  for (source, subscription) in watched.iter_mut().zip(subscriptions) {
    source.observed = Conditions(subscription.revents());
  }

  Ok(count)
}

pub fn wait_sources(
  watched: &mut [WatchSource<'_>],
  timeout: Option<&Duration>,
) -> io::Result<u64> {
  let deadline = timeout
    .copied()
    .map(Timespec::try_from)
    .transpose()
    .map_err(io::Error::other)?;
  wait_until(watched, deadline.as_ref())
}

fn wait_until(watched: &mut [WatchSource<'_>], deadline: Option<&Timespec>) -> io::Result<u64> {
  let first = match watched.first() {
    None => return poll_sources(watched, &mut [], deadline),
    Some(source) => source,
  };
  let mut local: [_; 16] = std::array::from_fn(|_| PollFd::from(first));
  let mut larger;
  let subscriptions = match local.get_mut(..watched.len()) {
    Some(slots) => {
      for (slot, source) in slots.iter_mut().zip(watched.iter()) {
        *slot = PollFd::from(source);
      }

      slots
    }
    None => {
      larger = watched.iter().map(PollFd::from).collect::<Vec<_>>();
      larger.as_mut_slice()
    }
  };

  poll_sources(watched, subscriptions, deadline)
}

pub fn nonblocking(source: impl AsFd) -> io::Result<()> {
  let flags = rustix::fs::fcntl_getfl(&source)?;
  rustix::fs::fcntl_setfl(source, flags | rustix::fs::OFlags::NONBLOCK)?;
  Ok(())
}

pub fn transfer_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
  rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).map_err(io::Error::from)
}

pub fn notification_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
  use rustix::pipe::{PipeFlags, pipe_with};
  pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).map_err(io::Error::from)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The native byte count indexes the supplied byte slice at the I/O boundary."
  )
)]
pub fn read_available(source: impl AsFd, buffer: &mut [u8]) -> io::Result<usize> {
  rustix::io::read(source, buffer).map_err(io::Error::from)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "The native byte count indexes the supplied byte slice at the I/O boundary."
  )
)]
pub fn write_available(source: impl AsFd, bytes: &[u8]) -> io::Result<usize> {
  rustix::io::write(source, bytes).map_err(io::Error::from)
}

pub struct OriginalMode<'a> {
  source: BorrowedFd<'a>,
  flags: rustix::fs::OFlags,
}

impl OriginalMode<'_> {
  pub fn restore(self) -> io::Result<()> {
    let checked_value = rustix::fs::fcntl_setfl(self.source, self.flags)?;
    Ok(checked_value)
  }
}

pub fn temporarily_nonblocking(source: BorrowedFd<'_>) -> io::Result<OriginalMode<'_>> {
  let flags = rustix::fs::fcntl_getfl(source)?;
  rustix::fs::fcntl_setfl(source, flags | rustix::fs::OFlags::NONBLOCK)?;
  Ok(OriginalMode { source, flags })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Inheritance {
  CloseOnExec,
  Inherited,
}

pub fn inheritance(source: impl AsFd) -> io::Result<Inheritance> {
  let flags = rustix::io::fcntl_getfd(source)?;
  Ok(match (flags & rustix::io::FdFlags::CLOEXEC).bits() {
    0 => Inheritance::Inherited,
    _ => Inheritance::CloseOnExec,
  })
}

#[cfg(target_os = "linux")]
pub fn restrict_process_dumps() -> io::Result<()> {
  use rustix::process::{DumpableBehavior, set_dumpable_behavior};
  let checked_value = set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
  Ok(checked_value)
}

#[cfg(target_os = "linux")]
pub mod memory;

#[cfg(all(target_os = "linux", feature = "packets"))]
pub mod packets;

#[cfg(target_os = "linux")]
pub mod registrations;

pub struct OpenFileLimit(rustix::process::Rlimit);

pub fn limit_open_files(count: u64) -> io::Result<OpenFileLimit> {
  use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

  let previous = getrlimit(Resource::Nofile);
  setrlimit(
    Resource::Nofile,
    Rlimit {
      current: Some(count),
      maximum: previous.maximum,
    },
  )?;
  Ok(OpenFileLimit(previous))
}

impl OpenFileLimit {
  pub fn restore(self) -> io::Result<()> {
    use rustix::process::{Resource, setrlimit};
    let checked_value = setrlimit(Resource::Nofile, self.0)?;
    Ok(checked_value)
  }
}

#[cfg(test)]
mod tests;
