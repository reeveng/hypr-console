//! A single synchronous writer. Only a successful write replaces the last
//! checkpoint. The exclusive borrow covers both submission and completion.

use console_core_state_machine_contract::Fit;
use console_core_state_machine_contract::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};

pub struct Checkpoint<T> {
  saved: Option<T>,
}

pub trait Record {
  const SERVICES: &'static [Service];

  fn covers(&self, candidate: &Self) -> Result<Coverage, Never>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
  Current,
  Different,
}

impl Coverage {
  pub fn between<T: PartialEq + ?Sized>(saved: &T, candidate: &T) -> Result<Self, Never> {
    let Ok(fit) = Fit::between(saved, candidate);
    Ok(match fit {
      Fit::Same => Self::Current,
      Fit::Different => Self::Different,
    })
  }
}

enum Request<T> {
  Offer(T),
  Saved(T),
  Failed,
}

struct Write<T>(T);

impl<T: Record> EffectDependencies for Write<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(T::SERVICES)
  }
}

struct Writer<T>(core::marker::PhantomData<T>);

#[doc = "Owner = The writer exclusively borrows the checkpoint and owns the candidate until storage returns."]
#[doc = "Lifetime = 1 synchronous write per uncovered offer"]
#[doc = "Cost = 1 coverage comparison and at most one write per offer"]
#[doc = "Failure = A failed write leaves the confirmed record unchanged."]
#[doc = "Recovery = Restore the saved record and offer any uncovered candidate again."]
#[doc = "Late events = The exclusive driver reports the outcome before another offer can enter."]
#[doc = "Authorize Initialize by checkpoint owner -> none"]
#[doc = "Authorize Offer by checkpoint owner -> Write"]
#[doc = "Authorize Saved by synchronous writer -> none"]
#[doc = "Authorize Failed by synchronous writer -> none"]
impl<T: Record> SingleEffectMachine for Writer<T> {
  type Input = ();
  type State = Option<T>;
  type Request = Request<T>;
  type Effect = Write<T>;

  fn initialize(
    _: &(),
    previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Write<T>>, Never> {
    Ok(SingleTransition {
      state: previous.flatten(),
      effect: None,
    })
  }

  fn handle(
    saved: Self::State,
    request: Request<T>,
  ) -> Result<SingleTransition<Self::State, Write<T>>, Never> {
    match request {
      Request::Offer(candidate) => offer(saved, candidate),
      Request::Saved(record) => Ok(SingleTransition {
        state: Some(record),
        effect: None,
      }),
      Request::Failed => Ok(SingleTransition {
        state: saved,
        effect: None,
      }),
    }
  }
}

fn offer<T: Record>(
  saved: Option<T>,
  candidate: T,
) -> Result<SingleTransition<Option<T>, Write<T>>, Never> {
  let Ok(coverage) = match &saved {
    Some(record) => record.covers(&candidate),
    None => Ok(Coverage::Different),
  };

  match coverage {
    Coverage::Current => Ok(SingleTransition {
      state: saved,
      effect: None,
    }),
    Coverage::Different => Ok(SingleTransition {
      state: saved,
      effect: Some(Write(candidate)),
    }),
  }
}

impl<T: Record> Checkpoint<T> {
  pub fn empty() -> Result<Self, Never> {
    let Ok(initial) = Writer::initialize(&(), None);
    Ok(Self {
      saved: initial.state,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn record<Dependency, Failure>(
    &mut self,
    candidate: T,
    write: impl FnOnce(&T, &mut Dependency) -> Result<(), Failure>,
  ) -> impl Effect<(), Failure, Dependency> {
    move |service: &mut Dependency| {
      let saved = self.saved.take();
      let Ok(turn) = Writer::handle(saved, Request::Offer(candidate));
      let (reply, result) = match turn.effect {
        Some(Write(value)) => match write(&value, service) {
          Ok(()) => (Request::Saved(value), Ok(())),
          Err(fault) => (Request::Failed, Err(fault)),
        },
        None => {
          self.saved = turn.state;
          return Ok(());
        }
      };
      let Ok(done) = Writer::handle(turn.state, reply);
      self.saved = done.state;

      result
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  struct Position(u32);

  impl Record for Position {
    const SERVICES: &'static [Service] = &[Service::Session];

    fn covers(&self, candidate: &Self) -> Result<Coverage, Never> {
      Coverage::between(&self.0, &candidate.0)
    }
  }

  #[test]
  fn a_failed_write_preserves_the_saved_position_and_allows_retry() {
    let Ok(mut checkpoint) = Checkpoint::empty();
    let mut attempts = 0_u32;
    let write = |_: &Position, count: &mut u32| {
      *count = count.within_limits_add(1);

      match *count {
        1 | 3 => Err("offline"),
        _ => Ok(()),
      }
    };

    for (position, expected, writes) in [
      (0, Err("offline"), 1),
      (0, Ok(()), 2),
      (0, Ok(()), 2),
      (2, Err("offline"), 3),
      (0, Ok(()), 3),
      (2, Ok(()), 4),
      (2, Ok(()), 4),
    ] {
      let save = checkpoint.record(Position(position), write);
      let result = save.run(&mut attempts);
      assert_eq!(result, expected);
      assert_eq!(attempts, writes);
    }
  }
}
