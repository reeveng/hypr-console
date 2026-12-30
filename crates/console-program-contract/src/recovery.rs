//! One application-owned recovery item. All times are elapsed in one run.
//! The provider binds operation numbers to a fresh writer generation. It
//! must fence old writes before reporting Covered, retirement or revocation.
//! Never persist this scheduler, its clock or a live capability in the draft.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};
use core::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
  Ephemeral,
  Reopen,
  Draft,
  Reconcile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
  Unchanged,
  Edited,
  Covered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultOfWrite {
  Committed,
  Transient,
  Refused,
  Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
  Changed(Change),
  Poll,
  Prepare,
  CancelPrepare,
  Finished(Write, ResultOfWrite),
  Receipt(Write, ResultOfWrite),
  Revoke,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
  pub now: Duration,
  pub event: Event,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write {
  pub operation: u64,
  pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
  Publish(Write),
  Lookup(Write),
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem])
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attempt {
  First,
  Second,
  Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
  Current,
  Due(Duration),
  Writing(Write),
  Checking(Write),
  Unresolved(Write),
  Held,
  Revoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramCheckpoint {
  policy: Policy,
  phase: Phase,
  latest: u64,
  operation: u64,
  attempt: Attempt,
  follow_up: Option<Duration>,
  required: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
  Ephemeral,
  Current(u64),
  Pending,
  AtRisk,
}

impl ProgramCheckpoint {
  pub fn new(policy: Policy) -> Result<Self, Never> {
    Ok(Self {
      policy,
      phase: Phase::Current,
      latest: 0,
      operation: 0,
      attempt: Attempt::First,
      follow_up: None,
      required: None,
    })
  }

  pub fn due(&self) -> Result<Option<Duration>, Never> {
    Ok(match self.phase {
      Phase::Due(at) => Some(at),
      Phase::Current
      | Phase::Writing(_)
      | Phase::Checking(_)
      | Phase::Unresolved(_)
      | Phase::Held
      | Phase::Revoked => None,
    })
  }

  pub fn coverage(&self) -> Result<Coverage, Never> {
    Ok(match (self.policy, self.phase) {
      (_, Phase::Revoked | Phase::Held | Phase::Unresolved(_)) => Coverage::AtRisk,
      (Policy::Ephemeral, _) => Coverage::Ephemeral,
      (_, Phase::Current) => Coverage::Current(self.latest),
      _ => Coverage::Pending,
    })
  }

  pub fn send(&mut self, now: Duration, event: Event) -> Result<Option<Action>, Never> {
    self.observe(Request { now, event })
  }

  fn advance(&mut self, now: Duration, event: Event) -> Result<Option<Action>, Never> {
    match (self.phase, self.policy, event) {
      (_, _, Event::Revoke) => self.phase = Phase::Revoked,
      (Phase::Revoked, _, _) | (_, Policy::Ephemeral, _) => {}
      (_, _, Event::Changed(change)) => return self.changed(now, change),
      (_, _, Event::Poll) => return self.poll(now),
      (
        _,
        _,
        Event::Prepare | Event::CancelPrepare | Event::Finished(..) | Event::Receipt(..),
      ) => {
        return self.coordinate(now, event);
      }
    }

    Ok(None)
  }

  fn coordinate(&mut self, now: Duration, event: Event) -> Result<Option<Action>, Never> {
    match (self.phase, event) {
      (_, Event::CancelPrepare) => self.required = None,
      (_, Event::Prepare) => return self.prepare(),
      (Phase::Writing(write), Event::Finished(ticket, outcome))
      | (Phase::Checking(write), Event::Receipt(ticket, outcome)) => {
        return self.settle(now, write, ticket, outcome);
      }
      (
        _,
        Event::Changed(_)
        | Event::Poll
        | Event::Revoke
        | Event::Finished(..)
        | Event::Receipt(..),
      ) => {}
    }

    Ok(None)
  }

  fn changed(&mut self, now: Duration, change: Change) -> Result<Option<Action>, Never> {
    match change {
      Change::Covered => {
        self.phase = Phase::Current;
        self.attempt = Attempt::First;
        self.follow_up = None;
        self.required = None;
      }
      Change::Edited => return self.edited(now),
      Change::Unchanged => {}
    }

    Ok(None)
  }

  fn edited(&mut self, now: Duration) -> Result<Option<Action>, Never> {
    self.latest = match self.latest.checked_add(1) {
      Some(next) => next,
      None => {
        self.phase = Phase::Revoked;
        return Ok(None);
      }
    };
    let due = now.within_limits_add(Duration::from_secs(30));

    match self.phase {
      Phase::Current | Phase::Held => {
        self.attempt = Attempt::First;
        self.phase = Phase::Due(due);
      }
      Phase::Writing(_) | Phase::Checking(_) | Phase::Unresolved(_) => {
        self.follow_up.get_or_insert(due);
      }
      Phase::Due(_) | Phase::Revoked => {}
    }

    Ok(None)
  }

  fn poll(&mut self, now: Duration) -> Result<Option<Action>, Never> {
    let Ok(due) = self.due();

    match due.map(|at| at.cmp(&now)) {
      Some(Ordering::Less | Ordering::Equal) => self.publish(),
      Some(Ordering::Greater) | None => Ok(None),
    }
  }

  fn prepare(&mut self) -> Result<Option<Action>, Never> {
    match self.phase {
      Phase::Current | Phase::Revoked => return Ok(None),
      Phase::Due(_) | Phase::Held => {
        self.required = Some(self.latest);
        self.attempt = Attempt::First;
        return self.publish();
      }
      Phase::Unresolved(write) => {
        self.required = Some(self.latest);
        self.phase = Phase::Checking(write);
        return Ok(Some(Action::Lookup(write)));
      }
      Phase::Writing(_) | Phase::Checking(_) => self.required = Some(self.latest),
    }

    Ok(None)
  }

  fn publish(&mut self) -> Result<Option<Action>, Never> {
    let operation = match self.operation.checked_add(1) {
      Some(next) => next,
      None => {
        self.phase = Phase::Revoked;
        return Ok(None);
      }
    };
    self.operation = operation;
    let write = Write {
      operation,
      revision: self.latest,
    };
    self.follow_up = None;
    self.phase = Phase::Writing(write);
    Ok(Some(Action::Publish(write)))
  }

  fn settle(
    &mut self,
    now: Duration,
    write: Write,
    ticket: Write,
    outcome: ResultOfWrite,
  ) -> Result<Option<Action>, Never> {
    match (ticket == write).then_some(write) {
      Some(active) => self.complete(now, active, outcome),
      None => Ok(None),
    }
  }

  fn complete(
    &mut self,
    now: Duration,
    write: Write,
    outcome: ResultOfWrite,
  ) -> Result<Option<Action>, Never> {
    match outcome {
      ResultOfWrite::Committed => return self.committed(now, write),
      ResultOfWrite::Unknown => return self.uncertain(write),
      ResultOfWrite::Refused => self.phase = Phase::Held,
      ResultOfWrite::Transient => return self.retry(now),
    }

    Ok(None)
  }

  fn committed(&mut self, now: Duration, write: Write) -> Result<Option<Action>, Never> {
    self.attempt = Attempt::First;
    self.phase = match self.follow_up.take() {
      None => Phase::Current,
      Some(due) => Phase::Due(due),
    };

    match self
      .required
      .take()
      .map(|target| target.cmp(&write.revision))
    {
      Some(Ordering::Greater) => self.publish(),
      Some(Ordering::Equal | Ordering::Less) | None => self.poll(now),
    }
  }

  fn uncertain(&mut self, write: Write) -> Result<Option<Action>, Never> {
    match self.phase {
      Phase::Writing(_) => {
        self.phase = Phase::Checking(write);
        return Ok(Some(Action::Lookup(write)));
      }
      Phase::Checking(_) => self.phase = Phase::Unresolved(write),
      Phase::Current | Phase::Due(_) | Phase::Unresolved(_) | Phase::Held | Phase::Revoked => {}
    }

    Ok(None)
  }

  fn retry(&mut self, now: Duration) -> Result<Option<Action>, Never> {
    let (attempt, delay) = match self.attempt {
      Attempt::First => (Attempt::Second, 5),
      Attempt::Second => (Attempt::Last, 15),
      Attempt::Last => {
        self.phase = Phase::Held;
        return Ok(None);
      }
    };
    self.attempt = attempt;
    self.phase = Phase::Due(now.within_limits_add(Duration::from_secs(delay)));
    Ok(None)
  }
}

#[doc = "Owner = one authenticated program item and its bounded storage reservation"]
#[doc = "Lifetime = 1 turn per request, one provider deadline per attempt"]
#[doc = "Cost = 1 active write and one coalesced revision, at most two timed retries"]
#[doc = "Failure = hold dirty work and the last durable copy"]
#[doc = "Recovery = query the matching receipt before repeating an uncertain write"]
#[doc = "Late events = require both matching phase and operation in this writer generation"]
#[doc = "Authorize Initialize by the owner opening a fresh item -> none"]
#[doc = "Authorize Request by the item driver -> Publish, Lookup"]
#[doc = "The editor changes coverage. The coordinator can prepare or cancel."]
#[doc = "Only a due poll or prepare can begin publication without settling an earlier write."]
#[doc = "The writer reports completion and the provider answers receipt lookups."]
#[doc = "The authority owner can revoke the item at any phase."]
impl SingleEffectMachine for ProgramCheckpoint {
  type Input = Policy;
  type State = Self;
  type Request = Request;
  type Effect = Action;

  fn initialize(
    policy: &Policy,
    _previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    let Ok(state) = Self::new(*policy);
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Action>, Never> {
    let Ok(effect) = state.advance(request.now, request.event);
    Ok(SingleTransition { state, effect })
  }
}
