//! Watch only log inodes the current OBS observation has opened.

use std::collections::{BTreeMap, btree_map::Entry};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};

use console_core_state_machine::Never;
use console_operating_system::Effect;
use console_operating_system::file_changes::notifications::{
  FileChange, notifications, read_changes, release, watch_file,
};
use console_operating_system::latch::{self, Activity, LocalWakeups, Ready};
use console_operating_system::program_runtime::{Delivery, Tell};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use console_stream_privacy::Observation;

type Identity = (u64, u64);

pub(crate) struct LogChanges {
  descriptor: OwnedFd,
  observed: BTreeMap<Identity, i32>,
  acknowledgements: File,
  _worker: Fiber<File, (), io::Error>,
}

impl LogChanges {
  pub(crate) fn start(tell: Tell<Observation>) -> io::Result<Self> {
    let (descriptor, reading) = Self::start_descriptor()?;
    let stop = LocalWakeups::run(latch::pipe())?;
    let acknowledgement = LocalWakeups::run(latch::pipe())?;
    let received = acknowledgement.waiting;
    let worker = LocalThreads::run(Fiber::start(stop.saying, move || {
      match watch(&reading, &stop.waiting, &tell, &received) {
        Ok(()) => Exit::Success(()),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    }))?;

    Ok(Self {
      descriptor,
      observed: BTreeMap::new(),
      acknowledgements: acknowledgement.saying,
      _worker: worker,
    })
  }

  fn start_descriptor() -> io::Result<(OwnedFd, OwnedFd)> {
    let descriptor = notifications()?;
    let reading = descriptor.try_clone()?;
    Ok((descriptor, reading))
  }

  pub(crate) fn observing(&self) -> Result<(), Never> {
    match latch::offer().run(&mut &self.acknowledgements) {
      Ok(latch::Notification::Active | latch::Notification::Closed) => {}
      Err(fault) => {
        console_core_logging::debug!("could not acknowledge the OBS log notification: {fault}");
      }
    }

    Ok(())
  }

  pub(crate) fn observe(&mut self, identity: Identity, file: &File) -> Result<(), Never> {
    match self.observed.entry(identity) {
      Entry::Occupied(_) => {}
      Entry::Vacant(slot) => match watch_file(&self.descriptor, file) {
        Ok(descriptor) => {
          let _watch = slot.insert(descriptor);
        }
        Err(fault) => {
          console_core_logging::debug!("could not watch the active OBS log: {fault}")
        }
      },
    }

    Ok(())
  }

  pub(crate) fn retain(&mut self, active: &BTreeMap<Identity, impl Sized>) -> Result<(), Never> {
    let retired = self
      .observed
      .extract_if(.., |identity, _| !active.contains_key(identity));

    for (_, descriptor) in retired {
      match release(&self.descriptor, descriptor) {
        Ok(()) => {}
        Err(fault) => console_core_logging::debug!("could not release an OBS log watch: {fault}"),
      }
    }

    Ok(())
  }
}

enum Announcement {
  Ready,
  AwaitingObservation,
}

fn watch(
  reading: &OwnedFd,
  stop: &OwnedFd,
  tell: &Tell<Observation>,
  mut received: &OwnedFd,
) -> io::Result<()> {
  let mut buffer = [MaybeUninit::uninit(); 4096];
  let mut announcement = Announcement::Ready;

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the log watcher waits for a kernel notification or its owner to close the stop pipe"
    )
  )]
  loop {
    let ready = LocalWakeups::run(latch::wait(stop.as_fd(), Some(reading.as_fd()), None))?;

    match ready {
      Ready::Stopped => return Ok(()),
      Ready::Elapsed => continue,
      Ready::Readable => {}
    }

    let changed = read_changes(reading, &mut buffer)?;

    match changed {
      FileChange::Unchanged => continue,
      FileChange::Modified => {}
    }

    let Ok(activity) = latch::drain_pending().run(&mut received);

    match (&announcement, activity) {
      (Announcement::AwaitingObservation, Activity::Idle) => continue,
      (Announcement::Ready, _) | (Announcement::AwaitingObservation, Activity::Signaled) => {}
    }

    let Ok(delivered) = tell.tell(Observation::LogsChanged);

    match delivered {
      Delivery::Yes => announcement = Announcement::AwaitingObservation,
      Delivery::Gone => return Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::LocalFiles;
  use console_core_atomic_writes::filesystem::{AppendFile, open_append};
  use std::io::Write;

  #[test]
  fn a_writer_wakes_the_observer_while_the_log_is_still_open()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut file = prepare_file()?;
    let descriptor = notifications()?;
    let _observed = watch_file(&descriptor, &file)?;
    file.write_all(b"==== Streaming Start ====\n")?;

    let observed = read_changes(&descriptor, &mut [MaybeUninit::uninit(); 4096])?;
    assert_eq!(observed, FileChange::Modified);

    Ok(())
  }

  #[cfg(test)]
  fn prepare_file() -> Result<File, Box<dyn std::error::Error>> {
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("obs-log-change"),
    )?;
    let file = LocalFiles::run(open_append(
      directory.join("current.txt"),
      AppendFile::CreateIfMissing,
    ))?;
    Ok(file)
  }
}
