//! The short records lock serializes admission, cancellation and settlement.
//! Never hold it across a systemd call. One durable slot records the accepted
//! receipt and absolute next intent before either projection changes. Every
//! writer finishes that slot before changing intent or admitting another run.

use std::cmp::Ordering;

use super::{
  Base, Completion, Entry, File, INVALID, Id, Intent, JobName, Key, LocalFiles, LocalPlaces,
  Lock, Records, SingleEffectMachine, Store, Task, WorkPolicy, filesystem, gone, io, next_files,
  parse_key, policy, read_bounded_text, specification, whole,
};
use crate::records::{self, ServiceReport};
use console_program_contract::background_job::lifecycle::{
  Exit, Lifecycle, Observation, Receipt, Run, Update,
};

const PENDING: &str = "settlement";
const LIMIT: u32 = 384;

pub(crate) fn lock_records() -> io::Result<File> {
  let store = Store::open()?;
  store.lock(Lock::Records)
}

pub(crate) fn recover_publication() -> io::Result<()> {
  let Ok(root) = LocalPlaces::run(Base::State.ours());
  match root {
    Some(state) => Store(state.join("jobs")).recover_if_pending(),
    None => Ok(()),
  }
}

pub fn record(name: &str, key: Option<Key>, id: Id, event: ServiceReport) -> io::Result<()> {
  let valid = JobName::try_from(name)?;
  let records = Records::open(valid)?;
  let store = Store::open()?;
  let completion = {
    let _writing = store.lock(Lock::Records)?;
    store.report(name, &records, Run { id, key }, event)?
  };

  match completion {
    Some(Completion::RecordAndDispatchFiles(_)) => match next_files(&store) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("continuing file jobs: {fault}"),
    },
    Some(Completion::Record(_)) | None => {}
  }
  Ok(())
}

impl Store {
  // A queue cancellation revokes the work itself. Seal its receipt in the
  // same transaction as retirement, before asking systemd to stop the unit.
  pub(super) fn cancel(&self, entry: &Entry, records: &Records) -> io::Result<()> {
    let mut slot = records.lifecycle()?;
    let run = match slot {
      Lifecycle::Running(run) | Lifecycle::Cancelling(run) => Run {
        key: Some(entry.key),
        ..run
      },
      Lifecycle::Finished(_) | Lifecycle::Idle => return self.save(entry),
    };
    let Ok(update) = slot.observe_event(Observation::Exited(run, Exit::Cancelled));
    let receipt = match update {
      Some(Update::Settled(receipt)) => receipt,
      None => return self.save(entry),
      Some(Update::Admitted(_) | Update::Cancelling(_)) => return Err(io::Error::from(INVALID)),
    };
    let Ok(name) = entry.name();
    Publication {
      name: &name,
      receipt,
      change: Some((entry.key, Intent::Removed)),
    }
    .commit(self, records)
  }

  fn report(
    &self,
    name: &str,
    records: &Records,
    run: Run,
    event: ServiceReport,
  ) -> io::Result<Option<Completion>> {
    let mut slot = records.lifecycle()?;
    let entry = match run.key {
      Some(key) => match self.read(key)? {
        Some(entry) => {
          let Ok(expected) = entry.name();
          match expected.as_str().cmp(name) {
            Ordering::Equal => Some(entry),
            Ordering::Less | Ordering::Greater => return rejected(event),
          }
        }
        None => return rejected(event),
      },
      None => None,
    };

    let exit = match event {
      ServiceReport::Started => {
        match entry {
          Some(queued) => super::require_startable(queued.intent)?,
          None => {}
        }
        let Ok(update) = slot.observe_event(Observation::Admit(run));
        match update {
          Some(Update::Admitted(accepted)) => records.admit(accepted)?,
          None => (slot == Lifecycle::Running(run))
            .then_some(())
            .ok_or(io::ErrorKind::AlreadyExists)?,
          Some(Update::Settled(_) | Update::Cancelling(_)) => {
            return Err(io::Error::from(INVALID));
          }
        }
        return Ok(None);
      }
      ServiceReport::Exited(exit) => exit,
    };

    let Ok(update) = slot.observe_event(Observation::Exited(run, exit.into()));
    let receipt = match update {
      Some(Update::Settled(receipt)) => receipt,
      None => return Ok(None),
      Some(Update::Admitted(_) | Update::Cancelling(_)) => return Err(io::Error::from(INVALID)),
    };
    let (change, completion) = match entry {
      Some(queued) => {
        let Ok(completion) = policy::completion(WorkPolicy::from(&queued.work), exit);
        let request = match completion {
          Completion::Record(request) | Completion::RecordAndDispatchFiles(request) => request,
        };
        let Ok(turn) = Task::handle(queued.intent, request);
        (Some((queued.key, turn.state)), Some(completion))
      }
      None => (None, None),
    };
    let accepted = Publication {
      name,
      receipt,
      change,
    };
    accepted.commit(self, records)?;
    Ok(completion)
  }

  pub(super) fn recover_if_pending(&self) -> io::Result<()> {
    let pending = crate::optional(LocalFiles::run(filesystem::link_metadata(
      self.0.join(PENDING),
    )))?;
    match pending {
      Some(_) => self.lock(Lock::Records).map(drop),
      None => Ok(()),
    }
  }

  fn clear_publication(&self) -> io::Result<()> {
    let path = self.0.join(PENDING);
    LocalFiles::run(gone(&path)).map_err(io::Error::other)?;
    LocalFiles::run(console_operating_system_atomic_writes::sync_parent_directory(&path))
      .map_err(io::Error::other)
  }

  pub(super) fn replay(
    &self,
    open: impl FnOnce(JobName<'_>) -> io::Result<Records>,
  ) -> io::Result<()> {
    let pending = crate::optional(LocalFiles::run(read_bounded_text(
      &self.0.join(PENDING),
      LIMIT,
    )))?;
    let text = match pending {
      Some(text) => text,
      None => return Ok(()),
    };
    let accepted = Publication::decode(&text)?;
    let name = JobName::try_from(accepted.name)?;
    let records = open(name)?;
    // A replacement may have been admitted by a different version of the
    // provider. Its active binding takes precedence over a stale journal.
    let expected = Run {
      id: accepted.receipt.id,
      key: accepted.change.map(|(key, _)| key),
    };
    let active = records.active_run()?;
    match active.map(|current| current.cmp(&expected)) {
      Some(Ordering::Less | Ordering::Greater) => self.clear_publication(),
      Some(Ordering::Equal) | None => accepted.publish(self, &records),
    }
  }
}

fn rejected(event: ServiceReport) -> io::Result<Option<Completion>> {
  match event {
    ServiceReport::Started => Err(io::Error::from(io::ErrorKind::Interrupted)),
    ServiceReport::Exited(_) => Ok(None),
  }
}

struct Publication<'a> {
  name: &'a str,
  receipt: Receipt,
  change: Option<(Key, Intent)>,
}

impl<'a> Publication<'a> {
  fn commit(&self, store: &Store, records: &Records) -> io::Result<()> {
    self.prepare(store)?;
    self.publish(store, records)
  }

  fn prepare(&self, store: &Store) -> io::Result<()> {
    let Ok(receipt) = records::encode(self.receipt);
    let change = match self.change {
      None => String::new(),
      Some((key, intent)) => {
        let tag = match intent {
          Intent::Removed => "removed",
          _ => {
            let (_, tag) = specification::STATES
              .into_iter()
              .find(|(state, _)| *state == intent)
              .ok_or(INVALID)?;
            tag
          }
        };
        format!("{key:032x} {tag}")
      }
    };
    let text = format!("{}\n{receipt}\n{change}", self.name);
    let size = u32::try_from(text.len()).map_err(|_| io::Error::from(INVALID))?;
    (size <= LIMIT).then_some(()).ok_or(INVALID)?;
    LocalFiles::run(whole(&store.0.join(PENDING), text.as_bytes())).map_err(io::Error::other)
  }

  fn decode(text: &'a str) -> io::Result<Self> {
    let (name, rest) = text.split_once('\n').ok_or(INVALID)?;
    let (result, queue) = rest.split_once('\n').ok_or(INVALID)?;
    let receipt = records::decode(result)?;
    let change = match queue {
      "" => None,
      _ => {
        let (token, tag) = queue.split_once(' ').ok_or(INVALID)?;
        let key = parse_key(token)?;
        let intent = match tag {
          "removed" => Intent::Removed,
          _ => {
            let (intent, _) = specification::STATES
              .into_iter()
              .find(|(_, field)| *field == tag)
              .ok_or(INVALID)?;
            intent
          }
        };
        Some((key, intent))
      }
    };
    Ok(Self {
      name,
      receipt,
      change,
    })
  }

  fn publish(&self, store: &Store, records: &Records) -> io::Result<()> {
    match self.change {
      Some((key, intent)) => match (store.read(key)?, intent) {
        (Some(mut entry), _) => {
          let Ok(expected) = entry.name();
          (expected == self.name).then_some(()).ok_or(INVALID)?;
          match entry.intent.cmp(&intent) {
            Ordering::Less | Ordering::Greater => {
              entry.intent = intent;
              store.save(&entry)?;
            }
            Ordering::Equal => {}
          }
        }
        (None, Intent::Removed) => {}
        (None, _) => return Err(io::Error::from(INVALID)),
      },
      None => {}
    }
    records.publish_receipt(self.receipt)?;
    store.clear_publication()
  }
}

#[cfg(test)]
mod tests {
  use super::super::{BuiltInJob, Entry, Outcome, ServiceExit, Status, Work};
  use super::*;
  use console_operating_system_atomic_writes::filesystem::TemporaryPath;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  type Failure = Box<dyn std::error::Error>;
  const NAME: &str = "music-library-analysis";
  const ACTIVE: &str = "background-job-music-library-analysis";

  fn fixture() -> Result<(TemporaryPath, Store, Records, Run, Key), Failure> {
    let path = LocalTemporaryDirectories::run(private("job-settlement"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| {
      console_core_logging::warn!("cleaning up settlement test: {fault}")
    });
    let store = Store(path.clone());
    let name = JobName::try_from(NAME)?;
    let Ok(records) = Records::under(path.clone(), name);
    LocalFiles::run(filesystem::create_folders(path.join(ACTIVE)))?;
    let Ok(key) = Key::from_bits(1);
    let Ok(id) = Id::from_bits(7);
    let run = Run { id, key: Some(key) };
    store.save(&Entry {
      key,
      work: Work::BuiltIn(BuiltInJob::AnalyzeMusic),
      intent: Intent::Ready,
      binding: None,
    })?;
    store.report(NAME, &records, run, ServiceReport::Started)?;
    Ok((owner, store, records, run, key))
  }

  #[test]
  fn stale_and_repeated_reports_cannot_change_either_projection() -> Result<(), Failure> {
    let (_owner, store, records, run, key) = fixture()?;
    let Ok(other) = Id::from_bits(8);
    let Ok(wrong) = Key::from_bits(2);
    let mut second = store.required(key)?;
    second.key = wrong;
    store.save(&second)?;
    for (name, reported) in [
      (NAME, Run { id: other, ..run }),
      (
        NAME,
        Run {
          key: Some(wrong),
          ..run
        },
      ),
      (NAME, Run { key: None, ..run }),
      ("other", run),
    ] {
      let done = ServiceReport::Exited(ServiceExit::Succeeded);
      assert_eq!(store.report(name, &records, reported, done)?, None);
      assert_eq!(records.lifecycle()?, Lifecycle::Running(run));
      assert_eq!(store.required(key)?.intent, Intent::Ready);
      assert_eq!(store.required(wrong)?.intent, Intent::Ready);
    }
    let failed = ServiceReport::Exited(ServiceExit::Failed);
    assert!(store.report(NAME, &records, run, failed)?.is_some());
    let late = ServiceReport::Exited(ServiceExit::Succeeded);
    assert_eq!(store.report(NAME, &records, run, late)?, None);
    assert_eq!(store.required(key)?.intent, Intent::Retry);
    assert_eq!(
      records.lifecycle()?,
      Lifecycle::Finished(Receipt {
        id: run.id,
        outcome: Outcome::Failed,
      })
    );
    Ok(())
  }

  #[test]
  fn paused_and_replaced_work_cannot_admit_another_invocation() -> Result<(), Failure> {
    let (_owner, store, records, run, key) = fixture()?;
    let Ok(other) = Id::from_bits(8);
    let next = Run { id: other, ..run };
    let start = || store.report(NAME, &records, next, ServiceReport::Started);
    assert!(start().is_err_and(|fault| fault.kind() == io::ErrorKind::AlreadyExists));
    let mut entry = store.required(key)?;
    entry.intent = Intent::Paused;
    store.save(&entry)?;
    records.cancel(run.id)?;
    let stopped = ServiceReport::Exited(ServiceExit::Killed);
    let _completion = store.report(NAME, &records, run, stopped)?;
    assert!(start().is_err_and(|fault| fault.kind() == io::ErrorKind::Interrupted));
    assert_eq!(store.required(key)?.intent, Intent::Paused);
    assert_eq!(
      records.lifecycle()?,
      Lifecycle::Finished(Receipt {
        id: run.id,
        outcome: Outcome::Cancelled,
      })
    );
    Ok(())
  }

  #[test]
  fn interrupted_publication_replays_the_decision_even_after_systemd_cleanup()
  -> Result<(), Failure> {
    for intent in [Intent::Retry, Intent::Removed] {
      let (_owner, store, records, run, key) = fixture()?;
      let outcome = match intent {
        Intent::Removed => Outcome::Succeeded,
        _ => Outcome::Failed,
      };
      let receipt = Receipt {
        id: run.id,
        outcome,
      };
      let accepted = Publication {
        name: NAME,
        receipt,
        change: Some((key, intent)),
      };
      accepted.prepare(&store)?;
      let blocked = store.0.join(ACTIVE).with_extension("outcome");
      LocalFiles::run(filesystem::create_folders(&blocked))?;
      assert!(accepted.publish(&store, &records).is_err());
      LocalFiles::run(filesystem::remove_directory(&blocked))?;
      LocalFiles::run(gone(&store.0.join(ACTIVE).join("invocation")))?;
      LocalFiles::run(filesystem::remove_directory(&store.0.join(ACTIVE)))?;
      let reopened = Store(store.0.clone());
      for _ in 0..2 {
        let observed = records.status_with(|| {
          reopened.replay(|name| {
            let Ok(saved) = Records::under(reopened.0.clone(), name);
            Ok(saved)
          })
        })?;
        let expected = (intent != Intent::Removed).then_some(intent);
        assert_eq!(reopened.read(key)?.map(|entry| entry.intent), expected);
        assert_eq!(
          super::super::attempt_outcome(run.id, observed)?,
          Some(outcome)
        );
        assert_eq!(
          observed,
          Status::Finished {
            id: run.id,
            outcome
          }
        );
      }
    }
    Ok(())
  }

  #[test]
  fn cancelled_and_retired_work_cannot_be_revived_by_a_late_exit() -> Result<(), Failure> {
    let (_owner, store, records, run, key) = fixture()?;
    let mut entry = store.required(key)?;
    entry.intent = Intent::Removed;
    store.cancel(&entry, &records)?;
    store.report(
      NAME,
      &records,
      run,
      ServiceReport::Exited(ServiceExit::Killed),
    )?;
    store.report(
      NAME,
      &records,
      run,
      ServiceReport::Exited(ServiceExit::Succeeded),
    )?;
    assert_eq!(store.read(key)?, None);
    assert_eq!(
      records.lifecycle()?,
      Lifecycle::Finished(Receipt {
        id: run.id,
        outcome: Outcome::Cancelled,
      })
    );
    Ok(())
  }

  #[test]
  fn replay_does_not_settle_a_replacement_invocation() -> Result<(), Failure> {
    let (_owner, store, records, run, key) = fixture()?;
    let Ok(next) = Id::from_bits(9);
    let replacement = Run { id: next, ..run };
    Publication {
      name: NAME,
      receipt: Receipt {
        id: run.id,
        outcome: Outcome::Succeeded,
      },
      change: Some((key, Intent::Removed)),
    }
    .prepare(&store)?;
    records.admit(replacement)?;
    store.replay(|name| {
      let Ok(saved) = Records::under(store.0.clone(), name);
      Ok(saved)
    })?;
    assert_eq!(store.required(key)?.intent, Intent::Ready);
    assert_eq!(records.lifecycle()?, Lifecycle::Running(replacement));
    assert_eq!(records.last_outcome()?, Status::Idle);
    Ok(())
  }

  #[test]
  fn only_the_first_current_file_exit_releases_a_slot() -> Result<(), Failure> {
    use super::super::{FileOperation, Request};
    let (_owner, store, _, _, key) = fixture()?;
    let file = Entry {
      key,
      work: Work::File {
        path: "/fixture".to_owned(),
        operation: FileOperation::ConvertFolder,
      },
      intent: Intent::Ready,
      binding: Some("stamp".to_owned()),
    };
    store.save(&file)?;
    let Ok(name) = file.name();
    let valid = JobName::try_from(name.as_str())?;
    let Ok(records) = Records::under(store.0.clone(), valid);
    LocalFiles::run(filesystem::create_folders(
      store.0.join(format!("background-job-{name}")),
    ))?;
    let Ok(id) = Id::from_bits(10);
    let Ok(old) = Id::from_bits(9);
    let run = Run { id, key: Some(key) };
    store.report(&name, &records, run, ServiceReport::Started)?;
    let finish = |run| {
      store.report(
        &name,
        &records,
        run,
        ServiceReport::Exited(ServiceExit::Succeeded),
      )
    };
    assert_eq!(finish(Run { id: old, ..run })?, None);
    assert_eq!(records.last_outcome()?, Status::Idle);
    assert_eq!(
      finish(run)?,
      Some(Completion::RecordAndDispatchFiles(Request::Succeeded))
    );
    assert_eq!(finish(run)?, None);
    assert_eq!(
      records.last_outcome()?,
      Status::Finished {
        id,
        outcome: Outcome::Succeeded
      }
    );
    Ok(())
  }
}
