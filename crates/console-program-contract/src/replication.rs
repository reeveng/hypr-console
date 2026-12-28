//! A store is scoped to the granted peers and files. Commit verifies the
//! version and durably records the placement and receipt together. Release
//! checks the live retention promise and local generation in the same change
//! that drops the local bytes. Neither operation deletes the library entry.

use core::cmp::Ordering;

use crate::services::Grant;
use console_core_computer_concepts::Equality;
use console_core_effect::portable::Effect;
pub use console_core_state_machine::handoff::{
  Action, Handoff, Outcome, Plan, Reply, Source, State, Step,
};
pub use console_core_state_machine::identity::{Device, Operation};
use console_core_state_machine::{Never, RestorableMachine, Service};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
  pub namespace: u128,
  pub identity: [u8; 16],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
  pub file: File,
  pub revision: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replica {
  pub device: Device,
  pub version: Version,
  pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
  Temporary,
  Responsible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
  Free,
  Pinned,
  InUse,
  Saving,
  Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sync {
  Pending,
  RetainedBy(Replica),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Local {
  pub replica: Replica,
  pub placement: Placement,
  pub protection: Protection,
  pub sync: Sync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
  Denied,
  SameDevice,
  Offline,
  Full,
  Changed,
  Protected,
  NotRetained,
  Damaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
  KeepTemporarily,
  Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transfer {
  pub operation: Operation,
  pub grant: Grant,
  pub source: Replica,
  pub destination: Device,
  pub intent: Intent,
}

impl Plan for Transfer {
  type Error = Failure;
  const SERVICES: &'static [Service] = &[Service::FileSystem];

  fn after_commit(&self) -> Result<Source, Never> {
    Ok(match self.intent {
      Intent::KeepTemporarily => Source::Keep,
      Intent::Move => Source::Release,
    })
  }
}

impl Transfer {
  pub fn validate_release(self, current: Local, destination: Local) -> Result<(), Failure> {
    match (self.intent, current.protection) {
      (Intent::Move, Protection::Free) => {}
      (Intent::KeepTemporarily, _)
      | (_, Protection::Pinned | Protection::InUse | Protection::Saving | Protection::Conflict) =>
      {
        return Err(Failure::Protected);
      }
    }

    match (
      Equality::from(current.replica == self.source),
      Equality::from(destination.replica.device == self.destination),
    ) {
      (Equality::Equal, Equality::Equal) => destination.retains(self.source),
      (Equality::Unequal, Equality::Equal)
      | (Equality::Unequal, Equality::Unequal)
      | (Equality::Equal, Equality::Unequal) => Err(Failure::Changed),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reclaim {
  local: Replica,
  retained: Replica,
}

impl Local {
  fn retains(self, source: Replica) -> Result<(), Failure> {
    match self.placement {
      Placement::Temporary => Err(Failure::NotRetained),
      Placement::Responsible => source.covered_by(self.replica),
    }
  }

  pub fn under_pressure(self) -> Result<Reclaim, Failure> {
    match (self.placement, self.protection) {
      (Placement::Temporary, Protection::Free) => {}
      (Placement::Responsible, _)
      | (_, Protection::Pinned | Protection::InUse | Protection::Saving | Protection::Conflict) =>
      {
        return Err(Failure::Protected);
      }
    }

    let retained = match self.sync {
      Sync::Pending => return Err(Failure::NotRetained),
      Sync::RetainedBy(remote) => remote,
    };

    self.replica.covered_by(retained)?;

    Ok(Reclaim {
      local: self.replica,
      retained,
    })
  }
}

impl Replica {
  fn covered_by(self, retained: Replica) -> Result<(), Failure> {
    match (
      Equality::from(self.device == retained.device),
      Equality::from(self.version == retained.version),
    ) {
      (Equality::Unequal, Equality::Equal) => Ok(()),
      (Equality::Equal, Equality::Equal)
      | (Equality::Equal, Equality::Unequal)
      | (Equality::Unequal, Equality::Unequal) => Err(Failure::NotRetained),
    }
  }
}

impl Reclaim {
  pub fn local(&self) -> Result<Replica, Never> {
    Ok(self.local)
  }

  pub fn retained(&self) -> Result<Replica, Never> {
    Ok(self.retained)
  }

  pub fn validate(&self, current: Local, responsible: Local) -> Result<(), Failure> {
    let candidate = current.under_pressure()?;

    match (
      Equality::from(candidate == *self),
      Equality::from(self.retained == responsible.replica),
    ) {
      (Equality::Equal, Equality::Equal) => responsible.retains(current.replica),
      (Equality::Unequal, Equality::Equal)
      | (Equality::Unequal, Equality::Unequal)
      | (Equality::Equal, Equality::Unequal) => Err(Failure::Changed),
    }
  }
}

pub trait Store {
  fn commit(&mut self, transfer: Transfer) -> Result<Outcome<Failure>, Never>;

  fn release(&mut self, transfer: Transfer) -> Result<Outcome<Failure>, Never>;

  fn inspect(&mut self, step: Step<Transfer>) -> Result<Outcome<Failure>, Never>;

  fn reclaim(&mut self, candidate: Reclaim) -> Result<(), Failure>;

  fn synchronize(&mut self, local: Replica, peer: Device) -> Result<Local, Failure>;
}

#[must_use = "run on a store that rechecks both replicas at removal"]
pub fn reclaim<P: Store>(candidate: Reclaim) -> impl Effect<(), Failure, P> {
  move |store: &mut P| store.reclaim(candidate)
}

#[must_use = "run at a scheduled opportunity or when a peer reconnects"]
pub fn synchronize<P: Store>(local: Replica, peer: Device) -> impl Effect<Local, Failure, P> {
  move |store: &mut P| store.synchronize(local, peer)
}

#[must_use = "return the result of this exact step to the handoff machine"]
pub fn perform<P: Store>(
  action: Action<Transfer>,
) -> impl Effect<Reply<Transfer, Failure>, Never, P> {
  move |store: &mut P| {
    let Ok(outcome) = match action {
      Action::Apply(Step::Commit(plan)) => store.commit(plan),
      Action::Apply(Step::Release(plan)) => store.release(plan),
      Action::Inspect(step) => store.inspect(step),
    };

    Ok(Reply { action, outcome })
  }
}

pub type Progress = State<Transfer, Failure>;

#[must_use = "run with a granted replica store"]
pub fn transfer<P: Store>(
  plan: Transfer,
  previous: Option<Progress>,
  limit: u32,
) -> impl Effect<Progress, Never, P> {
  move |store: &mut P| {
    match plan.source.device.cmp(&plan.destination) {
      Ordering::Equal => return Ok(State::Refused(Step::Commit(plan), Failure::SameDevice)),
      Ordering::Less | Ordering::Greater => {}
    }

    Handoff::checkpoint(plan, previous, limit, perform).run(store)
  }
}
