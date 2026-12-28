use std::cmp::Ordering;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{
  Effect, LocalFiles, filesystem, open_lock_file, publish, read_bounded_text,
};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_places::{LocalPlaces, application_runtime};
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

        match current.cmp(&Some(id)) {
          Ordering::Equal => Err(io::Error::other(fault)),
          Ordering::Less | Ordering::Greater => Ok(()),
        }
      }
    }
  }

  pub(super) fn status(&self) -> io::Result<Status> {
    let metadata = optional(LocalFiles::run(filesystem::metadata(&self.active)))?;

    match metadata.reject(|entry| !entry.is_dir()) {
      Some(_directory) => self.active_id().map(Status::Running),
      None => self.last_outcome(),
    }
  }

  fn last_outcome(&self) -> io::Result<Status> {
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
        let Ok(outcome) = result.outcome(cancelled.as_deref(), &invocation);
        let Ok(field) = encoded_outcome(outcome);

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

impl ServiceExit {
  fn outcome(self, cancelled: Option<&str>, invocation: &str) -> Result<Outcome, Never> {
    Ok(match (self, cancelled == Some(invocation)) {
      (Self::Succeeded, _) => Outcome::Succeeded,
      (Self::Killed, true) => Outcome::Cancelled,
      (Self::Failed, _) | (Self::Killed, false) => Outcome::Failed,
    })
  }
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

pub fn record(name: &str, id: Id, event: ServiceReport) -> io::Result<()> {
  let valid_name = JobName::try_from(name)?;
  let records = Records::open(valid_name)?;

  records.record(id, event)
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

fn encoded_id(id: Id) -> Result<String, Never> {
  Ok(format!("{id:032x}"))
}

fn read_record(path: &Path) -> io::Result<Option<String>> {
  optional(LocalFiles::run(read_bounded_text(path, 64)))
}

fn parse_outcome(field: &str) -> io::Result<Outcome> {
  match field {
    "succeeded" => Ok(Outcome::Succeeded),
    "cancelled" => Ok(Outcome::Cancelled),
    "failed" => Ok(Outcome::Failed),
    _ => Err(io::Error::other("invalid job outcome")),
  }
}

fn decode(record: &str) -> io::Result<Status> {
  let (invocation, field) = record
    .split_once(' ')
    .ok_or_else(|| io::Error::other("invalid job outcome"))?;
  let id = parse_id(invocation)?;
  let outcome = parse_outcome(field)?;

  Ok(Status::Finished { id, outcome })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cancellation_only_explains_a_kill_of_the_marked_run() {
    use Outcome::{Cancelled, Failed, Succeeded};

    for (exit, row) in [
      (ServiceExit::Succeeded, [Succeeded; 3]),
      (ServiceExit::Failed, [Failed; 3]),
      (ServiceExit::Killed, [Failed, Failed, Cancelled]),
    ] {
      for (marker, expected) in [None, Some("old"), Some("live")].into_iter().zip(row) {
        let Ok(actual) = exit.outcome(marker, "live");
        assert_eq!(actual, expected);
        let Ok(field) = encoded_outcome(actual);
        assert!(parse_outcome(field).is_ok_and(|parsed| parsed == expected));
      }
    }
  }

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

  use console_core_atomic_writes::filesystem::TemporaryPath;

  fn active_records(name: &str) -> Result<(TemporaryPath, Records), Box<dyn std::error::Error>> {
    let runtime = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(name),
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
    let (_owner, records) = active_records("background-job-outcome")?;
    let Ok(prior) = Id::from_bits(12);
    let Ok(next) = Id::from_bits(13);
    records.record(prior, ServiceReport::Started)?;
    records.cancel(prior)?;
    records.record(next, ServiceReport::Exited(ServiceExit::Killed))?;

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
