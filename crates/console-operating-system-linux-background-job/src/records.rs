use std::cmp::Ordering;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{
  Effect, LocalFiles, filesystem, open_lock_file, publish, read_bounded_text,
};
use console_core_never::Never;
use console_core_places::{LocalPlaces, application_runtime};
use console_program_contract::background_job::{Id, Outcome, Status};

use super::{DIRECTORY_PREFIX, validated};

pub(super) struct Records {
  active: PathBuf,
  terminal: PathBuf,
  lock: PathBuf,
}

enum ActiveDirectory {
  Active,
  Absent,
}

impl From<bool> for ActiveDirectory {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Active,
      false => Self::Absent,
    }
  }
}

impl Records {
  pub(super) fn open(name: &str) -> io::Result<Self> {
    let Ok(runtime) = LocalPlaces::run(application_runtime());
    let root = runtime
      .ok_or_else(|| io::Error::other("a background job needs a user runtime directory"))?;

    let Ok(records) = Self::under(root, name);

    Ok(records)
  }

  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "both the submitter and the systemd helper validate the job name"
    )
  )]
  pub(super) fn under(root: PathBuf, name: &str) -> Result<Self, Never> {
    Ok(Self {
      active: root.join(format!("{DIRECTORY_PREFIX}{name}")),
      terminal: root.join(format!("{DIRECTORY_PREFIX}{name}.outcome")),
      lock: root.join(format!("job-lock-{name}")),
    })
  }

  pub(super) fn lock(&self) -> io::Result<File> {
    let parent = match self.lock.parent() {
      Some(root) => root,
      None => return Err(io::Error::other("a job lock needs a parent directory")),
    };
    LocalFiles::run(filesystem::create_folders(parent))?;
    let file = LocalFiles::run(open_lock_file(&self.lock))?;

    match filesystem::try_lock().run(&mut &file) {
      Ok(()) => Ok(file),
      Err(TryLockError::WouldBlock) => Err(io::Error::from(rustix::io::Errno::WOULDBLOCK)),
      Err(TryLockError::Error(fault)) => Err(fault),
    }
  }

  pub(super) fn active_id(&self) -> io::Result<Option<Id>> {
    let read = read_record(&self.active.join("invocation"))?;

    read.as_deref().map(parse_id).transpose()
  }

  pub(super) fn cancel(&self, id: Id) -> io::Result<()> {
    let Ok(invocation) = encoded_id(id);
    let result = LocalFiles::run(publish(
      &self.active.join("cancelled"),
      invocation.as_bytes(),
    ));

    match result {
      Ok(()) => Ok(()),
      Err(fault) => {
        let current = self.active_id()?;

        match current {
          Some(active) => match active.0.cmp(&id.0) {
            Ordering::Equal => Err(io::Error::other(fault)),
            Ordering::Less | Ordering::Greater => Ok(()),
          },
          None => Ok(()),
        }
      }
    }
  }

  pub(super) fn status(&self) -> io::Result<Status> {
    let directory = match LocalFiles::run(filesystem::metadata(&self.active)) {
      Ok(metadata) => ActiveDirectory::from(metadata.is_dir()),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => ActiveDirectory::Absent,
        Ordering::Less | Ordering::Greater => return Err(fault),
      },
    };

    match directory {
      ActiveDirectory::Active => return self.active_id().map(Status::Running),
      ActiveDirectory::Absent => {}
    }

    let terminal = read_record(&self.terminal)?;

    match terminal {
      Some(record) => decode(&record),
      None => Ok(Status::Idle),
    }
  }

  fn record(&self, id: Id, event: ServiceReport) -> io::Result<()> {
    let Ok(invocation) = encoded_id(id);
    let (path, message) = match event {
      ServiceReport::Started => (self.active.join("invocation"), invocation),
      ServiceReport::Exited(result) => {
        let cancelled = read_record(&self.active.join("cancelled"))?;
        let this_run = cancelled.as_deref().cmp(&Some(invocation.as_str()));
        let outcome = match (result, this_run) {
          (ServiceExit::Succeeded, _) => Outcome::Succeeded,
          (ServiceExit::Killed, Ordering::Equal) => Outcome::Cancelled,
          (ServiceExit::Killed, Ordering::Less | Ordering::Greater)
          | (ServiceExit::Failed, _) => Outcome::Failed,
        };
        let field = match outcome {
          Outcome::Succeeded => "succeeded",
          Outcome::Cancelled => "cancelled",
          Outcome::Failed => "failed",
        };

        (self.terminal.clone(), format!("{invocation} {field}"))
      }
    };

    LocalFiles::run(publish(&path, message.as_bytes())).map_err(io::Error::other)
  }
}

#[derive(Clone, Copy)]
pub enum ServiceExit {
  Succeeded,
  Killed,
  Failed,
}

pub enum ServiceReport {
  Started,
  Exited(ServiceExit),
}

pub fn record(name: &str, id: Id, event: ServiceReport) -> io::Result<()> {
  let valid_name = validated(name)?;
  let records = Records::open(valid_name)?;

  records.record(id, event)
}

pub fn parse_id(text: &str) -> io::Result<Id> {
  match text.len() {
    32 => u128::from_str_radix(text, 16)
      .map(Id)
      .map_err(io::Error::other),
    _ => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "invalid job invocation ID",
    )),
  }
}

fn encoded_id(Id(id): Id) -> Result<String, Never> {
  Ok(format!("{id:032x}"))
}

fn read_record(path: &Path) -> io::Result<Option<String>> {
  match LocalFiles::run(read_bounded_text(path, 64)) {
    Ok(text) => Ok(Some(text)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(None),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn decode(record: &str) -> io::Result<Status> {
  let (invocation, field) = record
    .split_once(' ')
    .ok_or_else(|| io::Error::other("invalid job outcome"))?;
  let id = parse_id(invocation)?;
  let outcome = match field {
    "succeeded" => Outcome::Succeeded,
    "cancelled" => Outcome::Cancelled,
    "failed" => Outcome::Failed,
    _ => return Err(io::Error::other("invalid job outcome")),
  };

  Ok(Status::Finished { id, outcome })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_active_job_from_an_older_release_runs_without_an_invocation_record()
  -> Result<(), Box<dyn std::error::Error>> {
    let runtime = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("background-job-upgrade"),
    )?;
    let Ok(records) = Records::under(runtime, "fixture");
    LocalFiles::run(filesystem::create_folders(&records.active))?;
    let active = records.status()?;

    assert_eq!(active, Status::Running(None));

    LocalFiles::run(filesystem::remove_directory(&records.active))?;
    let settled = records.status()?;

    assert_eq!(settled, Status::Idle);

    Ok(())
  }

  #[test]
  fn an_old_cancel_marker_cannot_change_a_new_runs_outcome()
  -> Result<(), Box<dyn std::error::Error>> {
    let runtime = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("background-job-outcome"),
    )?;
    let Ok(records) = Records::under(runtime, "fixture");
    LocalFiles::run(filesystem::create_folders(&records.active))?;
    records.record(Id(12), ServiceReport::Started)?;
    records.cancel(Id(12))?;
    records.record(Id(13), ServiceReport::Exited(ServiceExit::Killed))?;

    let terminal = read_record(&records.terminal)?;
    let saved = terminal.ok_or("missing outcome")?;
    let status = decode(&saved)?;
    assert_eq!(
      status,
      Status::Finished {
        id: Id(13),
        outcome: Outcome::Failed,
      }
    );

    Ok(())
  }
}
