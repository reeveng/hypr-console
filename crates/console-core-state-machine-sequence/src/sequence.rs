//! A sequence owns one outstanding request. Each stage occurs at most once
//! per operation. Recovery resubmits the same identity, so a provider must
//! recover its receipt before repeating a mutation.

use console_core_state_machine_contract::Fit;
use console_core_state_machine_contract::identity::Operation;
use console_core_state_machine_contract::{
  EffectDependencies, Never, RestorableMachine, Service, SingleEffectMachine, SingleTransition,
};
use core::marker::PhantomData;

pub trait Stage: EffectDependencies + Copy + Eq {
  type Reply;
  type Output;

  fn advance(self, reply: Self::Reply) -> Result<Next<Self, Self::Output>, Never>;
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Next<S, Output> {
  Run(S),
  Finish(Output),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Issued<S> {
  pub operation: Operation,
  pub stage: S,
}

impl<S: EffectDependencies> EffectDependencies for Issued<S> {
  fn services(&self) -> Result<&'static [Service], Never> {
    self.stage.services()
  }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Completion<S, Reply> {
  pub request: Issued<S>,
  pub reply: Reply,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum State<S, Output> {
  Pending(Issued<S>),
  Finished(Operation, Output),
  MismatchedOperation,
}

pub struct Sequence<S>(PhantomData<S>);

type Turn<S> = SingleTransition<State<S, <S as Stage>::Output>, Issued<S>>;

impl<S: Stage> RestorableMachine for Sequence<S> {}

#[doc = "Owner = The sequence driver owns one issued stage for an immutable operation."]
#[doc = "Lifetime = 1 operation until a terminal stage or driver teardown"]
#[doc = "Cost = 1 issued stage at most per completion"]
#[doc = "Failure = An inconsistent restored identity halts the sequence."]
#[doc = "Recovery = Resume the pending stage using the original receipt identity."]
#[doc = "Late events = Only a matching operation and stage can advance."]
#[doc = "Authorize Initialize by operation owner -> Issued"]
#[doc = "Authorize Completion by stage provider -> Issued"]
impl<S: Stage> SingleEffectMachine for Sequence<S> {
  type Input = Issued<S>;
  type State = State<S, S::Output>;
  type Request = Completion<S, S::Reply>;
  type Effect = Issued<S>;

  fn initialize(first: &Issued<S>, previous: Option<Self::State>) -> Result<Turn<S>, Never> {
    match previous {
      None => issue(*first),
      Some(State::MismatchedOperation) => stop(State::MismatchedOperation),
      Some(State::Pending(request)) => resume(first, request.operation, State::Pending(request)),
      Some(State::Finished(saved, result)) => {
        resume(first, saved, State::Finished(saved, result))
      }
    }
  }

  fn handle(state: Self::State, event: Self::Request) -> Result<Turn<S>, Never> {
    let request = match state {
      State::Pending(request) => request,
      State::Finished(..) | State::MismatchedOperation => return stop(state),
    };

    let Ok(fit) = Fit::between(&request, &event.request);

    match fit {
      Fit::Same => advance(request, event.reply),
      Fit::Different => stop(state),
    }
  }
}

fn resume<S: Stage>(
  first: &Issued<S>,
  saved: Operation,
  state: State<S, S::Output>,
) -> Result<Turn<S>, Never> {
  let Ok(fit) = Fit::between(&saved, &first.operation);

  match fit {
    Fit::Different => stop(State::MismatchedOperation),
    Fit::Same => match state {
      State::Pending(request) => issue(request),
      State::Finished(..) | State::MismatchedOperation => stop(state),
    },
  }
}

fn advance<S: Stage>(request: Issued<S>, reply: S::Reply) -> Result<Turn<S>, Never> {
  let Ok(next) = request.stage.advance(reply);

  match next {
    Next::Run(stage) => issue(Issued {
      operation: request.operation,
      stage,
    }),
    Next::Finish(result) => stop(State::Finished(request.operation, result)),
  }
}

fn issue<S: Stage>(request: Issued<S>) -> Result<Turn<S>, Never> {
  Ok(SingleTransition {
    state: State::Pending(request),
    effect: Some(request),
  })
}

fn stop<S: Stage>(state: State<S, S::Output>) -> Result<Turn<S>, Never> {
  Ok(SingleTransition {
    state,
    effect: None,
  })
}
