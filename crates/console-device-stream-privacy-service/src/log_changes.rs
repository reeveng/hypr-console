//! Watch only log inodes the current OBS observation has opened.

use std::collections::{BTreeMap, btree_map::Entry};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};

use console_core_iteration::{Step, iterate};
use console_core_state_machine::{Never, distinct::Distinct};
use console_operating_system::Effect;
use console_operating_system::file_changes::notifications::{
  FileChange, notifications, read_changes, release, watch_file,
};
use console_operating_system::latch::{self, Activity, LocalWakeups, Ready};
use console_operating_system::program_runtime::{Delivery, Tell};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use console_device_stream_privacy_service::Observation;

type Identity = (u64, u64);

pub(crate) struct LogChanges {
  descriptor: File,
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
      watch_exit(watch(&reading, &stop.waiting, &tell, &received))
    }))?;

    Ok(Self {
      descriptor,
      observed: BTreeMap::new(),
      acknowledgements: acknowledgement.saying,
      _worker: worker,
    })
  }

  fn start_descriptor() -> io::Result<(File, File)> {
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

#[must_use]
fn watch_exit(result: io::Result<()>) -> Exit<(), io::Error> {
  match result {
    Ok(()) => Exit::Success(()),
    Err(fault) => Exit::Failure(Cause::Fail(fault)),
  }
}

fn announcement(
  pending: &mut Distinct<Observation>,
  acknowledgement: Activity,
) -> Result<Option<Observation>, Never> {
  match acknowledgement {
    Activity::Idle => {}
    Activity::Signaled => {
      let Ok(()) = pending.invalidate();
    }
  }

  let Ok(changed) = pending.changed(Observation::LogsChanged);
  Ok(changed.copied())
}

fn next_change(
  reading: &File,
  stop: &OwnedFd,
  buffer: &mut [MaybeUninit<u8>],
) -> io::Result<Option<FileChange>> {
  let ready = LocalWakeups::run(latch::wait(stop.as_fd(), Some(reading.as_fd()), None))?;

  match ready {
    Ready::Stopped => Ok(None),
    Ready::Elapsed => Ok(Some(FileChange::Unchanged)),
    Ready::Readable => read_changes(reading, buffer).map(Some),
  }
}

fn watch(
  reading: &File,
  stop: &OwnedFd,
  tell: &Tell<Observation>,
  received: &OwnedFd,
) -> io::Result<()> {
  let mut buffer = [MaybeUninit::uninit(); 4096];
  let outcome = iterate(
    (Distinct::Unknown, buffer.as_mut_slice()),
    |(pending, room)| {
      Ok(match next_change(reading, stop, room) {
        Err(fault) => Step::Halt(Err(fault)),
        Ok(None) => Step::Halt(Ok(())),
        Ok(Some(FileChange::Unchanged)) => Step::Again((pending, room)),
        Ok(Some(FileChange::Modified)) => {
          let Ok(step) = deliver((pending, room), received, tell);
          step
        }
      })
    },
  )
  .map_err(io::Error::other)?;

  outcome
}

type Watch<'a> = (Distinct<Observation>, &'a mut [MaybeUninit<u8>]);

fn deliver<'a>(
  (mut pending, room): Watch<'a>,
  mut received: &OwnedFd,
  tell: &Tell<Observation>,
) -> Result<Step<Watch<'a>, io::Result<()>>, Never> {
  let Ok(activity) = latch::drain_pending().run(&mut received);
  let Ok(notice) = announcement(&mut pending, activity);

  Ok(match notice {
    None => Step::Again((pending, room)),
    Some(event) => match tell.tell(event) {
      Ok(Delivery::Yes) => Step::Again((pending, room)),
      Ok(Delivery::Gone) => Step::Halt(Ok(())),
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system_atomic_writes::filesystem::{AppendFile, open_append};
  use std::io::Write;

  #[test]
  fn changes_coalesce_until_the_observer_starts_another_read() {
    let mut pending = Distinct::Unknown;
    let notice = Some(Observation::LogsChanged);
    assert_eq!(announcement(&mut pending, Activity::Idle), Ok(notice));
    assert_eq!(announcement(&mut pending, Activity::Idle), Ok(None));
    assert_eq!(announcement(&mut pending, Activity::Signaled), Ok(notice));
    assert_eq!(announcement(&mut pending, Activity::Idle), Ok(None));
    assert_eq!(
      announcement(&mut Distinct::Unknown, Activity::Signaled),
      Ok(notice)
    );
  }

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
    let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("obs-log-change"),
    )?;
    let file = LocalFiles::run(open_append(
      directory.join("current.txt"),
      AppendFile::CreateIfMissing,
    ))?;
    Ok(file)
  }
}
