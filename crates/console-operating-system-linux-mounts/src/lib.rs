//! Watch mount changes in the caller's Linux mount namespace.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::fd::BorrowedFd;
use std::path::Path;

use console_operating_system_linux_descriptor_polling::{Conditions, WatchSource};

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_effect::portable::Effect;
use console_operating_system_linux_descriptor_polling::{LocalPolling, Wake};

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
    const QUIET: Conditions = Conditions::EMPTY;
    let mut descriptors = [
      WatchSource::from((stopped, Conditions::READABLE)),
      WatchSource::from((table, Conditions::PRIORITY)),
    ];
    let wake = console_operating_system_linux_descriptor_polling::wait(&mut descriptors, None)
      .run(polling)?;
    let [stop, mounts] = descriptors;

    match (wake, stop.observed, mounts.observed & Conditions::PRIORITY) {
      (Wake::Ready, QUIET, Conditions::PRIORITY) => Ok(Change::Mounts),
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
  use console_operating_system_linux_interprocess_communication::latch;
  use std::os::fd::AsFd;

  #[test]
  fn stopping_releases_a_watch_on_the_current_mount_namespace() -> io::Result<()> {
    let table = LocalFiles::run(open())?;
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    drop(stop.saying);

    let observed = wait(stop.waiting.as_fd(), &table).run(&mut LocalPolling)?;
    assert!(matches!(observed, Change::Stopped));

    Ok(())
  }
}
