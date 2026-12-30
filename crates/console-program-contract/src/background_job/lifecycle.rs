//! One named slot, one admitted invocation and at most one terminal receipt.
//! The queue key survives retries. The invocation does not.

use super::{Id, Key, Outcome, Status};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Run {
  pub id: Id,
  pub key: Option<Key>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
  pub id: Id,
  pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Exit {
  Succeeded,
  Failed,
  Killed,
  Cancelled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observation {
  Admit(Run),
  Cancel(Run),
  Exited(Run, Exit),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Update {
  Admitted(Run),
  Cancelling(Run),
  Settled(Receipt),
}

impl EffectDependencies for Update {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Lifecycle {
  #[default]
  Idle,
  Running(Run),
  Cancelling(Run),
  Finished(Receipt),
}

impl Lifecycle {
  pub fn status(self) -> Result<Status, Never> {
    Ok(match self {
      Self::Idle => Status::Idle,
      Self::Running(run) | Self::Cancelling(run) => Status::Running(Some(run.id)),
      Self::Finished(Receipt { id, outcome }) => Status::Finished { id, outcome },
    })
  }

  pub fn observe_event(&mut self, event: Observation) -> Result<Option<Update>, Never> {
    self.observe(event)
  }
}

type Turn = SingleTransition<Lifecycle, Update>;

#[doc = "Owner = The queue owns one slot and grants a fresh invocation to its worker."]
#[doc = "Lifetime = 1 invocation until terminal observation or queue teardown"]
#[doc = "Cost = 1 fixed-size receipt and at most one update per observation"]
#[doc = "Failure = An unexplained kill is failure. A cancellation request alone is not an exit."]
#[doc = "Recovery = Restore the accepted transition before admitting replacement work."]
#[doc = "Late events = Both identifiers must match and only the first exit seals the receipt."]
#[doc = "Authorize Initialize by queue owner -> none"]
#[doc = "Authorize Admit by queue owner -> Admitted"]
#[doc = "Authorize Cancel by queue owner -> Cancelling"]
#[doc = "Authorize Exited by process monitor -> Settled"]
impl SingleEffectMachine for Lifecycle {
  type Input = ();
  type State = Self;
  type Request = Observation;
  type Effect = Update;

  fn initialize((): &(), previous: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: match previous {
        Some(saved) => saved,
        None => Self::Idle,
      },
      effect: None,
    })
  }

  fn handle(state: Self, event: Observation) -> Result<Turn, Never> {
    let effect = match (state, event) {
      (Self::Idle, Observation::Admit(run)) => Some(Update::Admitted(run)),
      (Self::Finished(previous), Observation::Admit(run)) => {
        (previous.id != run.id).then_some(Update::Admitted(run))
      }
      (Self::Running(active), Observation::Cancel(run)) => {
        (active == run).then_some(Update::Cancelling(run))
      }
      (Self::Running(active) | Self::Cancelling(active), Observation::Exited(run, exit)) => {
        let outcome = match exit {
          Exit::Succeeded => Outcome::Succeeded,
          Exit::Failed => Outcome::Failed,
          Exit::Cancelled => Outcome::Cancelled,
          Exit::Killed => match state {
            Self::Cancelling(_) => Outcome::Cancelled,
            Self::Idle | Self::Running(_) | Self::Finished(_) => Outcome::Failed,
          },
        };
        (active == run).then_some(Update::Settled(Receipt {
          id: run.id,
          outcome,
        }))
      }
      (Self::Idle | Self::Finished(_), Observation::Cancel(_) | Observation::Exited(_, _))
      | (Self::Running(_) | Self::Cancelling(_), Observation::Admit(_))
      | (Self::Cancelling(_), Observation::Cancel(_)) => None,
    };
    let next = match effect {
      Some(Update::Admitted(run)) => Self::Running(run),
      Some(Update::Cancelling(run)) => Self::Cancelling(run),
      Some(Update::Settled(receipt)) => Self::Finished(receipt),
      None => state,
    };
    Ok(Turn {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cancellation_and_completion_belong_to_one_admission() {
    let Ok(id) = Id::from_bits(1);
    let Ok(next) = Id::from_bits(2);
    let Ok(key) = Key::from_bits(3);
    let run = Run { id, key: Some(key) };
    let replacement = Run { id: next, ..run };
    let mut slot = Lifecycle::Idle;
    assert_eq!(
      slot.observe(Observation::Exited(run, Exit::Succeeded)),
      Ok(None)
    );
    assert_eq!(
      slot.observe(Observation::Admit(run)),
      Ok(Some(Update::Admitted(run)))
    );
    assert_eq!(slot.observe(Observation::Admit(replacement)), Ok(None));

    for stale in [replacement, Run { id, key: None }] {
      assert_eq!(slot.observe(Observation::Cancel(stale)), Ok(None));
      assert_eq!(
        slot.observe(Observation::Exited(stale, Exit::Succeeded)),
        Ok(None)
      );
      assert_eq!(slot, Lifecycle::Running(run));
    }

    assert_eq!(
      slot.observe(Observation::Cancel(run)),
      Ok(Some(Update::Cancelling(run)))
    );
    assert_eq!(slot.observe(Observation::Cancel(run)), Ok(None));
    let receipt = Receipt {
      id,
      outcome: Outcome::Cancelled,
    };
    assert_eq!(
      slot.observe(Observation::Exited(run, Exit::Killed)),
      Ok(Some(Update::Settled(receipt)))
    );
    assert_eq!(
      slot.observe(Observation::Exited(run, Exit::Succeeded)),
      Ok(None)
    );
    assert_eq!(slot.observe(Observation::Admit(run)), Ok(None));
    assert_eq!(slot, Lifecycle::Finished(receipt));
    assert_eq!(
      slot.observe(Observation::Admit(replacement)),
      Ok(Some(Update::Admitted(replacement)))
    );
    assert_eq!(
      slot.observe(Observation::Exited(run, Exit::Failed)),
      Ok(None)
    );
    let Ok(_) = slot.observe(Observation::Exited(replacement, Exit::Killed));
    assert_eq!(
      slot.status(),
      Ok(Status::Finished {
        id: next,
        outcome: Outcome::Failed
      })
    );
  }
}
