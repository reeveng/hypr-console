//! Watch only log inodes the current OBS observation has opened.

use std::collections::{BTreeMap, btree_map::Entry};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};

use console_core_state_machine::Never;
use console_operating_system_files::transactions::descriptor_path;
use console_operating_system_linux::Effect;
use console_operating_system_linux::file_changes::NoticeBuffer;
use console_operating_system_linux::latch::{self, Activity, LocalWakeups, Ready};
use console_operating_system_linux::program_runtime::{Delivery, Tell};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use console_stream_privacy::Observation;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::{Errno, fcntl_dupfd_cloexec};

type Identity = (u64, u64);
const LOG_FLAGS: WatchFlags = WatchFlags::MODIFY
  .union(WatchFlags::MOVE_SELF)
  .union(WatchFlags::DELETE_SELF);
const LOG_CHANGES: ReadFlags = ReadFlags::MODIFY
  .union(ReadFlags::MOVE_SELF)
  .union(ReadFlags::DELETE_SELF)
  .union(ReadFlags::QUEUE_OVERFLOW);

pub(crate) struct LogChanges {
  descriptor: OwnedFd,
  observed: BTreeMap<Identity, i32>,
  acknowledgements: File,
  _worker: Fiber<File, (), io::Error>,
}

impl LogChanges {
  pub(crate) fn start(tell: Tell<Observation>) -> io::Result<Self> {
    let descriptor = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    let reading = fcntl_dupfd_cloexec(&descriptor, 3)?;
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
      match inotify::remove_watch(&self.descriptor, descriptor) {
        Ok(()) => {}
        Err(Errno::INVAL) => continue,
        Err(fault) => console_core_logging::debug!("could not release an OBS log watch: {fault}"),
      }
    }

    Ok(())
  }
}

fn watch_file(descriptor: &OwnedFd, file: &File) -> io::Result<i32> {
  let at = descriptor_path(&file.as_fd())?;
  let watch = inotify::add_watch(descriptor, at.as_path(), LOG_FLAGS)?;

  Ok(watch)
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
      LogChange::Unchanged => continue,
      LogChange::Modified => {}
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

#[derive(Debug, PartialEq, Eq)]
enum LogChange {
  Unchanged,
  Modified,
}

fn read_changes(reading: &OwnedFd, buffer: &mut [MaybeUninit<u8>]) -> io::Result<LogChange> {
  let mut reader = inotify::Reader::new(reading, buffer);
  let mut changes = ReadFlags::empty();

  for _ in 0..256 {
    match reader.next() {
      Ok(event) => changes |= event.events() & LOG_CHANGES,
      Err(Errno::INTR) => continue,
      Err(Errno::AGAIN) => break,
      Err(fault) => return Err(io::Error::from(fault)),
    }

    match NoticeBuffer::from(reader.is_buffer_empty()) {
      NoticeBuffer::Empty => break,
      NoticeBuffer::Buffered => {}
    }
  }

  Ok(match changes.bits() {
    0 => LogChange::Unchanged,
    _events => LogChange::Modified,
  })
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
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("obs-log-change"),
    )?;
    let mut file = LocalFiles::run(open_append(
      directory.join("current.txt"),
      AppendFile::CreateIfMissing,
    ))?;
    let descriptor = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    let _observed = watch_file(&descriptor, &file)?;
    file.write_all(b"==== Streaming Start ====\n")?;

    let observed = read_changes(&descriptor, &mut [MaybeUninit::uninit(); 4096])?;
    assert_eq!(observed, LogChange::Modified);

    Ok(())
  }
}
