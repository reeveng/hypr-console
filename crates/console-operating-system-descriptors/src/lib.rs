//! Unix event sources for hosted drivers. Portable machines receive the resulting
//! messages, never the source handles. A final message can arrive with a close.

#![cfg(unix)]
#![forbid(unsafe_code)]

use console_core_time::Duration;
use rustix::event::{PollFd, PollFlags, Timespec};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conditions(PollFlags);

/// A poll can report several conditions together, including readable data on hangup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
  Idle,
  Ready(Conditions),
}

impl Conditions {
  pub fn readiness(self) -> Readiness {
    match self.0.bits() {
      0 => Readiness::Idle,
      _ => Readiness::Ready(self),
    }
  }

  /// Return the subset of requested conditions reported in this poll.
  pub fn ready_for(self, interests: Self) -> Readiness {
    (self & interests).readiness()
  }

  pub const READABLE: Self = Self(PollFlags::IN);
  pub const WRITABLE: Self = Self(PollFlags::OUT);
  pub const PRIORITY: Self = Self(PollFlags::PRI);
  pub const CLOSED: Self = Self(PollFlags::HUP);
  #[cfg(target_os = "linux")]
  pub const INPUT_CLOSED: Self = Self(PollFlags::RDHUP);
  pub const FAILED: Self = Self(PollFlags::ERR);
  pub const INVALID: Self = Self(PollFlags::NVAL);

  pub const fn union(self, other: Self) -> Self {
    Self(self.0.union(other.0))
  }

  pub fn set(&mut self, other: Self, enabled: bool) {
    self.0.set(other.0, enabled);
  }

  pub const fn empty() -> Self {
    Self(PollFlags::empty())
  }

  pub const fn is_empty(self) -> bool {
    self.0.is_empty()
  }

  pub const fn contains(self, other: Self) -> bool {
    self.0.contains(other.0)
  }

  pub const fn intersects(self, other: Self) -> bool {
    self.0.intersects(other.0)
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
  observed: Conditions,
}

impl<'a> WatchSource<'a> {
  pub fn new(source: &'a (impl AsFd + ?Sized), interest: Conditions) -> Self {
    Self::borrowed(source.as_fd(), interest)
  }

  pub fn borrowed(source: BorrowedFd<'a>, interest: Conditions) -> Self {
    Self {
      source,
      interest,
      observed: Conditions::empty(),
    }
  }

  pub fn observed(&self) -> Conditions {
    self.observed
  }

  fn subscription(&self) -> PollFd<'a> {
    PollFd::from_borrowed_fd(self.source, self.interest.0)
  }
}

/// Preserve interruption so the owner can check its cancellation state and
/// recompute the remaining deadline. Common event loops fit on the stack.
pub fn wait_sources(
  watched: &mut [WatchSource<'_>],
  timeout: Option<&Duration>,
) -> io::Result<usize> {
  let deadline = timeout
    .copied()
    .map(Timespec::try_from)
    .transpose()
    .map_err(io::Error::other)?;
  let mut local: [_; 16];
  let mut larger;
  let subscriptions = match watched.first() {
    None => &mut [][..],
    Some(first) => {
      local = std::array::from_fn(|_| first.subscription());
      match local.get_mut(..watched.len()) {
        Some(slots) => {
          for (slot, source) in slots.iter_mut().zip(watched.iter()) {
            *slot = source.subscription();
          }
          slots
        }
        None => {
          larger = watched
            .iter()
            .map(WatchSource::subscription)
            .collect::<Vec<_>>();
          larger.as_mut_slice()
        }
      }
    }
  };
  let count = rustix::event::poll(subscriptions, deadline.as_ref())?;
  for (source, subscription) in watched.iter_mut().zip(subscriptions) {
    source.observed = Conditions(subscription.revents());
  }
  Ok(count)
}

pub fn nonblocking(source: impl AsFd) -> io::Result<()> {
  let flags = rustix::fs::fcntl_getfl(&source)?;
  rustix::fs::fcntl_setfl(source, flags | rustix::fs::OFlags::NONBLOCK)?;
  Ok(())
}

pub fn transfer_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
  Ok(rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?)
}

pub fn notification_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
  use rustix::pipe::{PipeFlags, pipe_with};
  Ok(pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?)
}

pub fn read_available(source: impl AsFd, buffer: &mut [u8]) -> io::Result<usize> {
  Ok(rustix::io::read(source, buffer)?)
}

pub fn write_available(source: impl AsFd, bytes: &[u8]) -> io::Result<usize> {
  Ok(rustix::io::write(source, bytes)?)
}

pub struct OriginalMode<'a> {
  source: BorrowedFd<'a>,
  flags: rustix::fs::OFlags,
}

impl OriginalMode<'_> {
  pub fn restore(self) -> io::Result<()> {
    Ok(rustix::fs::fcntl_setfl(self.source, self.flags)?)
  }
}

pub fn temporarily_nonblocking(source: BorrowedFd<'_>) -> io::Result<OriginalMode<'_>> {
  let flags = rustix::fs::fcntl_getfl(source)?;
  rustix::fs::fcntl_setfl(source, flags | rustix::fs::OFlags::NONBLOCK)?;
  Ok(OriginalMode { source, flags })
}

pub fn closes_on_exec(source: impl AsFd) -> io::Result<bool> {
  let flags = rustix::io::fcntl_getfd(source)?;
  Ok(flags.contains(rustix::io::FdFlags::CLOEXEC))
}

#[cfg(target_os = "linux")]
pub fn restrict_process_dumps() -> io::Result<()> {
  use rustix::process::{DumpableBehavior, set_dumpable_behavior};
  Ok(set_dumpable_behavior(DumpableBehavior::NotDumpable)?)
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
    Ok(setrlimit(Resource::Nofile, self.0)?)
  }
}

#[cfg(test)]
mod tests;
