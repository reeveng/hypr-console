//! Publish before retiring the previous owner. A plan identifies one immutable
//! operation, including its generation and both endpoints. Restoring a pending
//! step asks for its receipt instead of repeating a possible mutation.

use core::marker::PhantomData;

use crate::{EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
  Keep,
  Release,
}

pub trait Plan: Copy + Eq {
  type Error;
  const SERVICES: &'static [Service];

  fn after_commit(&self) -> Result<Source, Never>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(test, feature = "alloc"), derive(PartialOrd, Ord))]
pub enum Step<P> {
  Commit(P),
  Release(P),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(test, feature = "alloc"), derive(PartialOrd, Ord))]
pub enum Action<P> {
  Apply(Step<P>),
  Inspect(Step<P>),
}

impl<P: Plan> EffectDependencies for Action<P> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(P::SERVICES)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome<E> {
  Confirmed,
  Refused(E),
  NotApplied,
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply<P, E> {
  pub action: Action<P>,
  pub outcome: Outcome<E>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(test, feature = "alloc"), derive(PartialOrd, Ord))]
pub enum State<P, E> {
  Pending(Action<P>),
  Complete(P),
  Refused(Step<P>, E),
  MismatchedPlan,
}

pub struct Handoff<P>(PhantomData<P>);

type Turn<P> = SingleTransition<State<P, <P as Plan>::Error>, Action<P>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplyFit {
  ThisStep,
  AnotherStep,
}

impl From<bool> for ReplyFit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::ThisStep,
      false => Self::AnotherStep,
    }
  }
}

impl<P: Plan> crate::RestorableMachine for Handoff<P> {}

impl<P: Plan> State<P, P::Error> {
  fn restore(self, plan: &P) -> Result<Turn<P>, Never> {
    match self {
      State::MismatchedPlan => Ok(SingleTransition {
        state: self,
        effect: None,
      }),
      State::Pending(_) | State::Complete(_) | State::Refused(..) => restored(self, plan),
    }
  }
}

fn restored<P: Plan>(state: State<P, P::Error>, plan: &P) -> Result<Turn<P>, Never> {
  match state {
    State::Pending(Action::Apply(step) | Action::Inspect(step)) => restore_pending(plan, step),
    State::Complete(owner) | State::Refused(Step::Commit(owner) | Step::Release(owner), _) => {
      restore_settled(state, plan, owner)
    }
    State::MismatchedPlan => Ok(SingleTransition {
      state,
      effect: None,
    }),
  }
}

fn restore_pending<P: Plan>(plan: &P, step: Step<P>) -> Result<Turn<P>, Never> {
  let Ok(saved) = step_owner(step);
  let inspect = Action::Inspect(step);

  match ReplyFit::from(saved == *plan) {
    ReplyFit::AnotherStep => Ok(SingleTransition {
      state: State::MismatchedPlan,
      effect: None,
    }),
    ReplyFit::ThisStep => Ok(SingleTransition {
      state: State::Pending(inspect),
      effect: Some(inspect),
    }),
  }
}

fn restore_settled<P: Plan>(
  state: State<P, P::Error>,
  plan: &P,
  saved: P,
) -> Result<Turn<P>, Never> {
  match ReplyFit::from(saved == *plan) {
    ReplyFit::AnotherStep => Ok(SingleTransition {
      state: State::MismatchedPlan,
      effect: None,
    }),
    ReplyFit::ThisStep => Ok(SingleTransition {
      state,
      effect: None,
    }),
  }
}

fn step_owner<P>(step: Step<P>) -> Result<P, Never> {
  Ok(match step {
    Step::Commit(owner) | Step::Release(owner) => owner,
  })
}

#[doc = "Owner = The driver retains the immutable plan and one outstanding action."]
#[doc = "Lifetime = 1 transfer through confirmation, refusal or driver teardown"]
#[doc = "Cost = 1 action per response, with retries bounded by the driver"]
#[doc = "Failure = Uncertain mutations require inspection and refusal retains the failed step."]
#[doc = "Recovery = Restore only the same plan and inspect before replaying a pending mutation."]
#[doc = "Late events = Compare the whole pending action including plan identity before settling."]
#[doc = "Authorize Initialize by transfer owner -> Apply, Inspect"]
#[doc = "Authorize Reply by step provider -> Apply, Inspect"]
impl<P: Plan> SingleEffectMachine for Handoff<P> {
  type Input = P;
  type State = State<P, P::Error>;
  type Request = Reply<P, P::Error>;
  type Effect = Action<P>;

  fn initialize(plan: &P, previous: Option<Self::State>) -> Result<Turn<P>, Never> {
    match previous {
      Some(saved) => saved.restore(plan),
      None => {
        let action = Action::Apply(Step::Commit(*plan));
        Ok(SingleTransition {
          state: State::Pending(action),
          effect: Some(action),
        })
      }
    }
  }

  fn handle(state: Self::State, reply: Self::Request) -> Result<Turn<P>, Never> {
    let pending = match &state {
      State::Pending(action) => *action,
      State::Complete(_) | State::Refused(..) | State::MismatchedPlan => {
        return Ok(SingleTransition {
          state,
          effect: None,
        });
      }
    };

    match ReplyFit::from(pending == reply.action) {
      ReplyFit::AnotherStep => Ok(SingleTransition {
        state,
        effect: None,
      }),
      ReplyFit::ThisStep => settle_step(state, pending, reply.outcome),
    }
  }
}

fn settle_step<P: Plan>(
  state: State<P, P::Error>,
  pending: Action<P>,
  outcome: Outcome<P::Error>,
) -> Result<Turn<P>, Never> {
  let step = match pending {
    Action::Apply(step) | Action::Inspect(step) => step,
  };

  match outcome {
    Outcome::Refused(error) => Ok(SingleTransition {
      state: State::Refused(step, error),
      effect: None,
    }),
    Outcome::NotApplied => {
      let retry = Action::Apply(step);
      Ok(SingleTransition {
        state: State::Pending(retry),
        effect: Some(retry),
      })
    }
    Outcome::Unknown => unknown_reply(state, pending, step),
    Outcome::Confirmed => confirmed_reply(step),
  }
}

fn unknown_reply<P: Plan>(
  state: State<P, P::Error>,
  pending: Action<P>,
  step: Step<P>,
) -> Result<Turn<P>, Never> {
  match pending {
    Action::Apply(_) => {
      let inspect = Action::Inspect(step);
      Ok(SingleTransition {
        state: State::Pending(inspect),
        effect: Some(inspect),
      })
    }
    Action::Inspect(_) => Ok(SingleTransition {
      state,
      effect: None,
    }),
  }
}

fn confirmed_reply<P: Plan>(step: Step<P>) -> Result<Turn<P>, Never> {
  match step {
    Step::Release(plan) => Ok(SingleTransition {
      state: State::Complete(plan),
      effect: None,
    }),
    Step::Commit(plan) => after_commit(plan),
  }
}

fn after_commit<P: Plan>(plan: P) -> Result<Turn<P>, Never> {
  let Ok(source) = plan.after_commit();

  match source {
    Source::Keep => Ok(SingleTransition {
      state: State::Complete(plan),
      effect: None,
    }),
    Source::Release => {
      let release = Action::Apply(Step::Release(plan));
      Ok(SingleTransition {
        state: State::Pending(release),
        effect: Some(release),
      })
    }
  }
}

#[cfg(all(test, feature = "alloc"))]
mod exploration;
