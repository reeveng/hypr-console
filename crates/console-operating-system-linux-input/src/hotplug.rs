//! A descriptor that wakes the input owner when device nodes change.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;

use crate::{Effect, Service, device::INPUT};

pub struct Changes(OwnedFd);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
  Modified,
  Current,
}

impl Changes {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open<Dependency: Service>() -> impl Effect<Self, io::Error, Dependency> {
    Service::watch_changes
  }

  pub(super) fn watch() -> io::Result<Self> {
    let mask = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ATTRIB;

    watch_directory(Path::new(INPUT), mask).map(Self)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn observe<'watch>() -> impl Effect<Observation, io::Error, &'watch Self> {
    |watch: &mut &'watch Self| match rustix::io::read(&watch.0, &mut [0_u8; 4096]) {
      Ok(_bytes) => Ok(Observation::Modified),
      Err(Errno::AGAIN | Errno::INTR) => Ok(Observation::Current),
      Err(fault) => Err(io::Error::from(fault)),
    }
  }
}

impl AsFd for Changes {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

pub(super) fn watch_directory(directory: &Path, mask: WatchFlags) -> io::Result<OwnedFd> {
  let descriptor = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
  let _registered = inotify::add_watch(&descriptor, directory, mask)?;

  Ok(descriptor)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::run_shared;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private, private_under};

  #[test]
  fn an_unread_change_becomes_current_after_it_is_observed()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = LocalTemporaryDirectories::run(private("input-hotplug-observation"))?;
    let descriptor = watch_directory(&directory, WatchFlags::CREATE)?;
    let watch = Changes(descriptor);
    let before = run_shared(Changes::observe(), &watch)?;

    let node = LocalTemporaryDirectories::run(private_under(&directory, "new-device"))?;
    let arrived = run_shared(Changes::observe(), &watch)?;
    let after = run_shared(Changes::observe(), &watch)?;
    drop(watch);
    LocalFiles::run(filesystem::remove_directory(&node))?;
    LocalFiles::run(filesystem::remove_directory(&directory))?;

    assert_eq!(before, Observation::Current);
    assert_eq!(arrived, Observation::Modified);
    assert_eq!(after, Observation::Current);

    Ok(())
  }
}
