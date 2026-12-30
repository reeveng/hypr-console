//! Retain one named job and its terminal status independently of the requesting context.
//!
//! The queue reserves one receipt slot with each run. Its exclusive borrow
//! authorizes settlement for that run only. The first outcome seals the
//! record until the queue retires the job, including on failure or cancellation.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect::persistence::{Failure, Store, Stored, commit};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_program_contract::background_job::lifecycle::{
  Exit, Lifecycle, Observation, Run, Update,
};
use console_program_contract::background_job::{Id, Name, Outcome, Status};
use console_program_contract::services::kernel::Fault;

pub struct Job {
  pub name: Name,
  lifecycle: Lifecycle,
}

impl Job {
  #[doc = "The queue owner supplies a newly reserved identifier for each admitted run."]
  pub fn start(name: Name, id: Id) -> Result<Self, Never> {
    let mut lifecycle = Lifecycle::Idle;
    let Ok(_) = lifecycle.observe_event(Observation::Admit(Run { id, key: None }));
    Ok(Self { name, lifecycle })
  }

  pub fn status(&self) -> Result<Status, Never> {
    self.lifecycle.status()
  }

  pub fn settle(&mut self, run: Id, outcome: Outcome) -> Result<(), Fault> {
    commit(&run, None, outcome)
      .run(self)
      .map_err(|error| match error {
        Failure::Provider(fault) => fault,
        Failure::Conflict | Failure::Exhausted => Fault::Stale,
      })
  }
}

impl Store<Id, Outcome> for Job {
  type Error = Fault;

  fn read(&mut self, run: &Id) -> Result<Option<Stored<Outcome>>, Fault> {
    let (active, receipt) = match self.lifecycle {
      Lifecycle::Running(active) | Lifecycle::Cancelling(active) => (active.id, None),
      Lifecycle::Finished(receipt) => (
        receipt.id,
        Some(Stored {
          revision: u64::MAX,
          value: receipt.outcome,
        }),
      ),
      Lifecycle::Idle => return Err(Fault::Stale),
    };
    (active == *run).then_some(receipt).ok_or(Fault::Stale)
  }

  fn replace(
    &mut self,
    run: &Id,
    previous: Option<u64>,
    outcome: Outcome,
  ) -> Result<(), Failure<Fault>> {
    let current = self.read(run).map_err(Failure::Provider)?;

    match (current, previous) {
      (None, None) => {
        let exit = match outcome {
          Outcome::Succeeded => Exit::Succeeded,
          Outcome::Failed => Exit::Failed,
          Outcome::Cancelled => Exit::Cancelled,
        };
        let observed = Observation::Exited(
          Run {
            id: *run,
            key: None,
          },
          exit,
        );
        let Ok(update) = self.lifecycle.observe_event(observed);

        match update {
          Some(Update::Settled(_)) => Ok(()),
          _ => Err(Failure::Conflict),
        }
      }
      (Some(_), Some(u64::MAX)) => Err(Failure::Exhausted),
      (Some(_), _) | (None, Some(_)) => Err(Failure::Conflict),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_effect::persistence::load;

  #[test]
  fn cancellation_seals_the_receipt_before_a_late_completion() -> Result<(), Fault> {
    let Ok(run) = Id::from_bits(1);
    let Ok(mut job) = Job::start(Name("index"), run);
    let late = commit(&run, None, Outcome::Succeeded);
    assert_eq!(job.status(), Ok(Status::Running(Some(run))));
    assert_eq!(load(&run).run(&mut job), Ok(None));
    job.settle(run, Outcome::Cancelled)?;
    assert_eq!(late.run(&mut job), Err(Failure::Conflict));
    assert_eq!(
      commit(&run, Some(u64::MAX), Outcome::Succeeded).run(&mut job),
      Err(Failure::Exhausted)
    );
    assert_eq!(
      load(&run).run(&mut job),
      Ok(Some(Stored {
        revision: u64::MAX,
        value: Outcome::Cancelled
      }))
    );
    assert_eq!(
      job.status(),
      Ok(Status::Finished {
        id: run,
        outcome: Outcome::Cancelled
      })
    );
    Ok(())
  }

  #[test]
  fn a_reused_name_grants_no_access_to_the_new_run() -> Result<(), Fault> {
    let Ok(previous) = Id::from_bits(7);
    let Ok(current) = Id::from_bits(8);
    let Ok(mut job) = Job::start(Name("index"), current);
    assert_eq!(job.settle(previous, Outcome::Succeeded), Err(Fault::Stale));
    assert_eq!(
      load(&previous).run(&mut job),
      Err(Failure::Provider(Fault::Stale))
    );
    assert_eq!(
      commit(&current, Some(1), Outcome::Cancelled).run(&mut job),
      Err(Failure::Conflict)
    );
    assert_eq!(job.status(), Ok(Status::Running(Some(current))));
    job.settle(current, Outcome::Failed)?;
    assert_eq!(job.settle(current, Outcome::Succeeded), Err(Fault::Stale));
    assert_eq!(
      job.status(),
      Ok(Status::Finished {
        id: current,
        outcome: Outcome::Failed
      })
    );
    Ok(())
  }
}
