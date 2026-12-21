//! Watch mount changes in the caller's Linux mount namespace.

use std::fs::File;
use std::io;
use std::os::fd::BorrowedFd;
use std::path::Path;

use rustix::event::{PollFd, PollFlags};

use crate::Effect;
use crate::descriptor_wait::{self, LocalPolling, Wake};
use console_core_atomic_writes::{LocalFiles, filesystem};

pub const TABLE: &str = "/proc/self/mountinfo";

pub enum Change {
  Mounts,
  Stopped,
  Interrupted,
}

#[must_use = "this effect does nothing until it is run"]
pub fn open() -> impl Effect<File, io::Error, LocalFiles> {
  filesystem::open_read_only(Path::new(TABLE))
}

#[must_use = "this effect does nothing until it is run"]
pub fn wait<'stop, 'table>(
  stopped: BorrowedFd<'stop>,
  table: &'table File,
) -> impl Effect<Change, io::Error, LocalPolling> + use<'stop, 'table> {
  move |polling: &mut LocalPolling| {
    const QUIET: PollFlags = PollFlags::empty();
    let mut descriptors = [
      PollFd::from_borrowed_fd(stopped, PollFlags::IN),
      PollFd::new(table, PollFlags::PRI),
    ];
    let wake = descriptor_wait::wait(&mut descriptors, None).run(polling)?;
    let [stop, mounts] = descriptors;

    match (wake, stop.revents(), mounts.revents() & PollFlags::PRI) {
      (Wake::Ready, QUIET, PollFlags::PRI) => Ok(Change::Mounts),
      (Wake::Ready, QUIET, _) => Err(io::Error::other("watching the mount table ended")),
      (Wake::Ready, _, _) => Ok(Change::Stopped),
      (Wake::Interrupted, _, _) => Ok(Change::Interrupted),
      (Wake::TimedOut, _, _) => Err(io::Error::other("waiting for a mount change timed out")),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::fd::AsFd;

  #[test]
  fn stopping_releases_a_watch_on_the_current_mount_namespace() -> io::Result<()> {
    let table = LocalFiles::run(open())?;
    let stop = crate::latch::LocalWakeups::run(crate::latch::pipe())?;
    drop(stop.saying);

    let observed = wait(stop.waiting.as_fd(), &table).run(&mut LocalPolling)?;
    assert!(matches!(observed, Change::Stopped));

    Ok(())
  }
}
