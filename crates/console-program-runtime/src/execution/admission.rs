//! Charge work before the driver dispatches it. A refusal stops the run
//! without consuming part of a batch or publishing a queued wake.

use console_core_iteration::reject::*;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::Elapsed;
use core::cmp::Ordering;
use core::num::TryFromIntError;

use super::{ExecutionError, Limit};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Admission {
  pub(super) limit: Limit,
  previous: Elapsed,
  turns: u64,
  offered: u64,
}

pub(super) enum Charge {
  Turn,
  Observe(Elapsed),
  Offer(Result<u64, TryFromIntError>),
  Enqueue {
    pending: Result<u32, TryFromIntError>,
  },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Refusal {
  Turns(u64),
  Effects(u64),
  Queue(u32),
  Deadline(Elapsed),
  Backwards { previous: Elapsed, current: Elapsed },
}

impl EffectDependencies for Refusal {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Turns(_)
      | Self::Effects(_)
      | Self::Queue(_)
      | Self::Deadline(_)
      | Self::Backwards { .. } => &[],
    })
  }
}

impl<E, T> From<Refusal> for ExecutionError<E, T> {
  fn from(reason: Refusal) -> Self {
    match reason {
      Refusal::Turns(limit) => Self::TurnLimit(limit),
      Refusal::Effects(limit) => Self::EffectLimit(limit),
      Refusal::Queue(limit) => Self::QueueLimit(limit),
      Refusal::Deadline(limit) => Self::Deadline(limit),
      Refusal::Backwards { previous, current } => Self::ClockBackwards { previous, current },
    }
  }
}

#[doc = "Owner = The execution driver accounts for one program against the caller's limit."]
#[doc = "Lifetime = 1 run, ending on the first refusal, completion or execution error."]
#[doc = "Cost = 1 fixed size record. Each request checks at most 1 charge or clock reading."]
#[doc = "Failure = Refusal leaves the last admitted counters and clock unchanged and ends dispatch."]
#[doc = "Recovery = The driver releases the job scope before a fresh execution starts."]
#[doc = "Late events = An exclusive deadline rejects observed arrivals before delivery."]
#[doc = "Authorize Initialize by execution caller -> none"]
#[doc = "Authorize Turn by execution driver -> Turns"]
#[doc = "Authorize Observe by platform clock -> Backwards, Deadline"]
#[doc = "Authorize Offer by program transition -> Effects"]
#[doc = "Authorize Enqueue by execution queue owner -> Queue"]
impl SingleEffectMachine for Admission {
  type Input = (Limit, Elapsed);
  type State = Self;
  type Request = Charge;
  type Effect = Refusal;

  fn initialize(
    &(limit, previous): &Self::Input,
    _prior: Option<Self>,
  ) -> Result<SingleTransition<Self, Refusal>, Never> {
    Ok(SingleTransition {
      state: Self {
        limit,
        previous,
        turns: 0,
        offered: 0,
      },
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Charge) -> Result<SingleTransition<Self, Refusal>, Never> {
    let result = state.reserve(request);
    let effect = match result {
      Ok(()) => None,
      Err(reason) => Some(reason),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Admission {
  pub(super) fn admit(&mut self, work: Charge) -> Result<(), Refusal> {
    let Ok(refusal) = self.observe(work);

    match refusal {
      Some(reason) => Err(reason),
      None => Ok(()),
    }
  }

  pub(super) fn turns(&self) -> Result<u64, Never> {
    Ok(self.turns)
  }

  pub(super) fn cutoff(&self) -> Result<Option<Elapsed>, Never> {
    Ok(match self.limit {
      Limit::Budget { deadline, .. } => Some(deadline),
      Limit::Turns(_) | Limit::Unbounded => None,
    })
  }

  fn reserve(&mut self, work: Charge) -> Result<(), Refusal> {
    match work {
      Charge::Turn => self.turn(),
      Charge::Observe(current) => self.check_clock(current),
      Charge::Offer(count) => self.offer(count),
      Charge::Enqueue { pending } => self.enqueue(pending),
    }
  }

  fn turn(&mut self) -> Result<(), Refusal> {
    match self.limit {
      Limit::Turns(maximum) | Limit::Budget { turns: maximum, .. } => {
        (self.turns < maximum)
          .then_some(())
          .ok_or(Refusal::Turns(maximum))?;
      }
      Limit::Unbounded => {}
    }

    let turns = self.turns.checked_add(1).ok_or(Refusal::Turns(u64::MAX))?;
    self.turns = turns;
    Ok(())
  }

  fn check_clock(&mut self, current: Elapsed) -> Result<(), Refusal> {
    match current.cmp(&self.previous) {
      Ordering::Less => {
        return Err(Refusal::Backwards {
          previous: self.previous,
          current,
        });
      }
      Ordering::Equal | Ordering::Greater => {}
    }

    let Ok(cutoff) = self.cutoff();

    match cutoff {
      Some(deadline) => (current < deadline)
        .then_some(())
        .ok_or(Refusal::Deadline(deadline))?,
      None => {}
    }

    self.previous = current;
    Ok(())
  }

  fn offer(&mut self, count: Result<u64, TryFromIntError>) -> Result<(), Refusal> {
    match self.limit {
      Limit::Budget { effects, .. } => {
        let amount = count.map_err(|_| Refusal::Effects(effects))?;
        let offered = self
          .offered
          .checked_add(amount)
          .reject(|total| *total > effects)
          .ok_or(Refusal::Effects(effects))?;
        self.offered = offered;
      }
      Limit::Turns(_) | Limit::Unbounded => {}
    }

    Ok(())
  }

  fn enqueue(&self, pending: Result<u32, TryFromIntError>) -> Result<(), Refusal> {
    match self.limit {
      Limit::Budget { queued, .. } => {
        let used = pending.map_err(|_| Refusal::Queue(queued))?;
        (used < queued).then_some(()).ok_or(Refusal::Queue(queued))
      }
      Limit::Turns(_) | Limit::Unbounded => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;

  const END: Duration = Duration::from_secs(3);
  const LIMIT: Limit = Limit::Budget {
    turns: 1,
    deadline: END,
    effects: u64::MAX,
    queued: 1,
  };

  #[test]
  fn refusal_never_partially_commits_a_charge() {
    let Ok(initial) = Admission::initialize(&(LIMIT, Duration::ZERO), None);
    let mut budget = initial.state;
    assert_eq!(budget.admit(Charge::Turn), Ok(()));
    assert_eq!(budget.admit(Charge::Offer(Ok(u64::MAX))), Ok(()));
    assert_eq!(
      budget.admit(Charge::Observe(Duration::from_secs(1))),
      Ok(())
    );
    let full = budget;
    assert_eq!(
      budget.admit(Charge::Offer(Ok(1))),
      Err(Refusal::Effects(u64::MAX))
    );
    assert_eq!(budget.admit(Charge::Turn), Err(Refusal::Turns(1)));
    assert_eq!(
      budget.admit(Charge::Observe(END)),
      Err(Refusal::Deadline(END))
    );
    assert_eq!(
      budget.admit(Charge::Enqueue { pending: Ok(1) }),
      Err(Refusal::Queue(1))
    );
    assert_eq!(budget, full);
    let Ok(fresh) = Admission::initialize(&(LIMIT, Duration::ZERO), Some(full));
    assert_eq!(fresh.state, initial.state);
  }
}
