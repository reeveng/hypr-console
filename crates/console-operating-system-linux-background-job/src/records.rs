use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{
  Effect, LocalFiles, filesystem, open_lock_file, publish, read_bounded_text,
};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, application_runtime};
use console_program_contract::background_job::lifecycle::{
  Exit, Lifecycle, Observation, Receipt, Run, Update,
};
use console_program_contract::background_job::{Id, Key, Outcome, Status};

use super::{DIRECTORY_PREFIX, optional};

#[derive(Clone, Copy)]
pub(super) struct JobName<'a>(&'a str);

impl<'a> TryFrom<&'a str> for JobName<'a> {
  type Error = io::Error;

  fn try_from(name: &'a str) -> io::Result<Self> {
    let valid = name.as_bytes().first().is_some_and(|_| {
      name
        .bytes()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    });
    valid
      .then_some(Self(name))
      .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid background job name"))
  }
}

impl<'a> JobName<'a> {
  pub(super) fn text(self) -> Result<&'a str, Never> {
    Ok(self.0)
  }
}

struct RecordName(String);

impl AsRef<Path> for RecordName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub(super) struct Records {
  active: PathBuf,
  terminal: PathBuf,
  lock: PathBuf,
}

impl Records {
  pub(super) fn open(name: JobName<'_>) -> io::Result<Self> {
    let Ok(runtime) = LocalPlaces::run(application_runtime());
    let root = runtime
      .ok_or_else(|| io::Error::other("a background job needs a user runtime directory"))?;

    let Ok(records) = Self::under(root, name);

    Ok(records)
  }

  pub(super) fn under(root: PathBuf, JobName(name): JobName<'_>) -> Result<Self, Never> {
    let active = root.join(RecordName(format!("{DIRECTORY_PREFIX}{name}")));
    let terminal = active.with_extension("outcome");
    let lock = root.join(RecordName(format!("job-lock-{name}")));
    Ok(Self {
      active,
      terminal,
      lock,
    })
  }

  fn lock_file(&self) -> io::Result<File> {
    let parent = match self.lock.parent() {
      Some(root) => root,
      None => return Err(io::Error::other("a job lock needs a parent directory")),
    };
    LocalFiles::run(filesystem::create_folders(parent))?;
    LocalFiles::run(open_lock_file(&self.lock))
  }

  pub(super) fn lock(&self) -> io::Result<File> {
    let file = self.lock_file()?;

    match filesystem::try_lock().run(&mut &file) {
      Ok(()) => Ok(file),
      Err(TryLockError::WouldBlock) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Err(TryLockError::Error(fault)) => Err(fault),
    }
  }

  pub(super) fn active_run(&self) -> io::Result<Option<Run>> {
    let read = read_record(&self.active.join("invocation"))?;
    let text = match read {
      Some(text) => text,
      None => return Ok(None),
    };
    let (invocation, key) = match text.split_once(' ') {
      Some((id, field)) => (id, Some(parse_key(field)?)),
      None => (text.as_str(), None),
    };
    let id = parse_id(invocation)?;
    Ok(Some(Run { id, key }))
  }

  pub(super) fn active_id(&self) -> io::Result<Option<Id>> {
    let active = self.active_run()?;
    Ok(active.map(|run| run.id))
  }

  pub(super) fn lifecycle(&self) -> io::Result<Lifecycle> {
    let active = self.active_run()?;
    let last = self.last_outcome()?;
    let run = match active {
      Some(run) => run,
      None => {
        return Ok(match last {
          Status::Finished { id, outcome } => Lifecycle::Finished(Receipt { id, outcome }),
          Status::Idle | Status::Running(_) => Lifecycle::Idle,
        });
      }
    };
    let sealed = match last {
      Status::Finished { id, outcome } => (run.id == id).then_some(Receipt { id, outcome }),
      Status::Idle | Status::Running(_) => None,
    };
    match sealed {
      Some(receipt) => Ok(Lifecycle::Finished(receipt)),
      None => {
        let marker = read_record(&self.active.join("cancelled"))?;
        let cancelled = marker.as_deref().map(parse_id).transpose()?;
        let mut slot = Lifecycle::Running(run);
        match cancelled {
          Some(id) => {
            let Ok(_) = slot.observe_event(Observation::Cancel(Run { id, ..run }));
          }
          None => {}
        }
        Ok(slot)
      }
    }
  }

  pub(super) fn admit(&self, run: Run) -> io::Result<()> {
    let text = match run.key {
      Some(key) => format!("{:032x} {key:032x}", run.id),
      None => format!("{:032x}", run.id),
    };
    LocalFiles::run(publish(&self.active.join("invocation"), text.as_bytes()))
      .map_err(io::Error::other)
  }

  pub(super) fn cancel(&self, id: Id) -> io::Result<()> {
    let mut slot = self.lifecycle()?;
    let run = match slot {
      Lifecycle::Running(run) => run,
      Lifecycle::Idle | Lifecycle::Finished(_) | Lifecycle::Cancelling(_) => return Ok(()),
    };
    let Ok(update) = slot.observe_event(Observation::Cancel(Run { id, ..run }));
    match update {
      Some(Update::Cancelling(active)) => {
        let text = format!("{:032x}", active.id);
        LocalFiles::run(publish(&self.active.join("cancelled"), text.as_bytes()))
          .map_err(io::Error::other)
      }
      Some(Update::Admitted(_) | Update::Settled(_)) | None => Ok(()),
    }
  }

  pub(super) fn status(&self) -> io::Result<Status> {
    self.status_with(super::queue::recover_publication)
  }

  pub(super) fn status_with(
    &self,
    recover: impl FnOnce() -> io::Result<()>,
  ) -> io::Result<Status> {
    // Read the identity first. Checking the directory and then reading
    // the invocation can mistake normal cleanup for a legacy anonymous run.
    let active = self.active_id()?;
    match active {
      Some(id) => return Ok(Status::Running(Some(id))),
      None => {}
    }
    let metadata = optional(LocalFiles::run(filesystem::metadata(&self.active)))?;

    match metadata.reject(|entry| !entry.is_dir()) {
      Some(_directory) => Ok(Status::Running(None)),
      None => {
        // Check the journal *after* observing systemd cleanup. An exit helper
        // may have been interrupted since the waiter opened the queue.
        recover()?;
        self.last_outcome()
      }
    }
  }

  pub(super) fn last_outcome(&self) -> io::Result<Status> {
    let terminal = read_record(&self.terminal)?;

    match terminal {
      Some(record) => {
        let Receipt { id, outcome } = decode(&record)?;
        Ok(Status::Finished { id, outcome })
      }
      None => Ok(Status::Idle),
    }
  }

  pub(super) fn publish_receipt(&self, receipt: Receipt) -> io::Result<()> {
    let Ok(message) = encode(receipt);
    let parent = self.terminal.parent().ok_or(io::ErrorKind::InvalidInput)?;
    LocalFiles::run(filesystem::create_folders(parent))?;
    LocalFiles::run(publish(&self.terminal, message.as_bytes())).map_err(io::Error::other)
  }
}

#[derive(Clone, Copy)]
pub enum ServiceExit {
  Succeeded,
  Killed,
  Failed,
}

impl From<ServiceExit> for Exit {
  fn from(exit: ServiceExit) -> Self {
    match exit {
      ServiceExit::Succeeded => Self::Succeeded,
      ServiceExit::Killed => Self::Killed,
      ServiceExit::Failed => Self::Failed,
    }
  }
}

pub(super) fn encode(receipt: Receipt) -> Result<String, Never> {
  let Ok(field) = encoded_outcome(receipt.outcome);
  Ok(format!("{:032x} {field}", receipt.id))
}

fn encoded_outcome(outcome: Outcome) -> Result<&'static str, Never> {
  Ok(match outcome {
    Outcome::Succeeded => "succeeded",
    Outcome::Cancelled => "cancelled",
    Outcome::Failed => "failed",
  })
}

pub enum ServiceReport {
  Started,
  Exited(ServiceExit),
}

pub fn parse_id(text: &str) -> io::Result<Id> {
  let bits = parse_bits(text)?;
  let Ok(id) = Id::from_bits(bits);
  Ok(id)
}

pub fn parse_key(text: &str) -> io::Result<Key> {
  let bits = parse_bits(text)?;
  let Ok(key) = Key::from_bits(bits);
  Ok(key)
}

fn parse_bits(text: &str) -> io::Result<u128> {
  text
    .as_bytes()
    .as_array::<32>()
    .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    .then_some(())
    .ok_or(io::ErrorKind::InvalidData)?;
  u128::from_str_radix(text, 16).map_err(io::Error::other)
}

fn read_record(path: &Path) -> io::Result<Option<String>> {
  optional(LocalFiles::run(read_bounded_text(path, 65)))
}

fn parse_outcome(field: &str) -> io::Result<Outcome> {
  match field {
    "succeeded" => Ok(Outcome::Succeeded),
    "cancelled" => Ok(Outcome::Cancelled),
    "failed" => Ok(Outcome::Failed),
    _ => Err(io::Error::other("invalid job outcome")),
  }
}

pub(super) fn decode(record: &str) -> io::Result<Receipt> {
  let (invocation, field) = record
    .split_once(' ')
    .ok_or_else(|| io::Error::other("invalid job outcome"))?;
  let id = parse_id(invocation)?;
  let outcome = parse_outcome(field)?;

  Ok(Receipt { id, outcome })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn record_paths_require_single_systemd_job_names() -> io::Result<()> {
    for invalid in [
      "",
      "/",
      "../other",
      "work/child",
      "a.outcome",
      "NAME",
      "bad name",
    ] {
      assert!(
        JobName::try_from(invalid)
          .is_err_and(|fault| fault.kind() == io::ErrorKind::InvalidInput)
      );
    }

    let _valid = JobName::try_from("download-f0")?;
    Ok(())
  }

  use console_operating_system_atomic_writes::filesystem::TemporaryPath;

  fn active_records(name: &str) -> Result<(TemporaryPath, Records), Box<dyn std::error::Error>> {
    let runtime = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(name),
    )?;
    let Ok(owner) = TemporaryPath::directory(runtime, |_, fault| {
      console_core_logging::warn!("cleaning up job records: {fault}")
    });
    let Ok(records) = Records::under(owner.to_path_buf(), JobName("fixture"));
    LocalFiles::run(filesystem::create_folders(&records.active))?;
    Ok((owner, records))
  }

  #[test]
  fn an_active_job_from_an_older_release_runs_without_an_invocation_record()
  -> Result<(), Box<dyn std::error::Error>> {
    let (_owner, records) = active_records("background-job-upgrade")?;
    let active = records.status_with(|| Ok(()))?;

    assert_eq!(active, Status::Running(None));

    LocalFiles::run(filesystem::remove_directory(&records.active))?;
    let settled = records.status_with(|| Ok(()))?;

    assert_eq!(settled, Status::Idle);

    Ok(())
  }

  #[test]
  fn an_old_cancel_marker_cannot_change_a_new_runs_outcome()
  -> Result<(), Box<dyn std::error::Error>> {
    let (_owner, records) = active_records("background-job-outcome")?;
    let Ok(prior) = Id::from_bits(12);
    let Ok(next) = Id::from_bits(13);
    records.admit(Run {
      id: prior,
      key: None,
    })?;
    records.cancel(prior)?;
    let run = Run {
      id: next,
      key: None,
    };
    records.admit(run)?;
    let mut slot = records.lifecycle()?;
    let Ok(update) = slot.observe_event(Observation::Exited(run, Exit::Killed));
    let receipt = match update {
      Some(Update::Settled(receipt)) => receipt,
      _ => return Err(io::Error::other("missing receipt").into()),
    };
    records.publish_receipt(receipt)?;

    let status = records.last_outcome()?;
    assert_eq!(
      status,
      Status::Finished {
        id: next,
        outcome: Outcome::Failed,
      }
    );

    Ok(())
  }
}
