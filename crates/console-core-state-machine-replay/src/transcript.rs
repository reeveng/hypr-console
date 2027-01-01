//! Requests in, effects out, written down.
//!
//! A machine with no way to press it is a shape. What settles one is a list of
//! the requests it was sent and a list of what it decided, held side by side,
//! going red the moment the machine changes its mind about either. The
//! effects are kept per request rather than in one heap: a heap says that
//! somewhere in nine requests the menu was opened, and a transcript says it
//! was opened on the release and not on the press.
//!
//! `console-program-contract` had this first, for programs; it is here because
//! every machine is pressed the same way.

use alloc::vec::Vec;

use console_core_never::Never;
use console_core_number_conversion::index;

use console_core_state_machine_contract::{MultiEffectMachine, Queue};

#[doc = "One decision, before any of its ordered effects have been performed."]
pub enum Observation<'a, M: MultiEffectMachine> {
  Initialized {
    state: &'a M::State,
    effects: &'a [M::Effect],
  },
  Handled {
    before: &'a M::State,
    request: &'a M::Request,
    after: &'a M::State,
    effects: &'a [M::Effect],
  },
}

#[doc = "Check initialization and every request, including requests with no effects."]
#[doc = "Stop at the first rejection. Only verification needs a copy of the old state."]
pub fn verify<M: MultiEffectMachine<State: Clone, Request: Clone>, Fault>(
  input: &M::Input,
  requests: &[M::Request],
  mut check: impl FnMut(Observation<'_, M>) -> Result<(), Fault>,
) -> Result<M::State, Fault> {
  let mut state = checked_start::<M, _>(input, &mut check)?;

  for request in requests {
    let next = checked_step::<M, _>(&state, request, &mut check)?;
    state = next;
  }

  Ok(state)
}

pub(crate) fn checked_start<M: MultiEffectMachine, Fault>(
  input: &M::Input,
  mut check: impl FnMut(Observation<'_, M>) -> Result<(), Fault>,
) -> Result<M::State, Fault> {
  let Ok(initial) = M::initial_transition(input, None);
  check(Observation::Initialized {
    state: &initial.state,
    effects: &initial.effects,
  })?;
  Ok(initial.state)
}

pub(crate) fn checked_step<M: MultiEffectMachine<State: Clone, Request: Clone>, Fault>(
  before: &M::State,
  request: &M::Request,
  mut check: impl FnMut(Observation<'_, M>) -> Result<(), Fault>,
) -> Result<M::State, Fault> {
  let Ok(next) = M::transition(before.clone(), request.clone());
  check(Observation::Handled {
    before,
    request,
    after: &next.state,
    effects: &next.effects,
  })?;
  Ok(next.state)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step<R, E> {
  pub request: R,
  pub effects: Vec<E>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace<S, R, E> {
  pub state: S,
  pub initialized: Vec<E>,
  pub steps: Vec<Step<R, E>>,
}

impl<S, R, E: Clone> Trace<S, R, E> {
  pub fn effects(&self) -> Result<Vec<E>, Never> {
    Ok(
      self
        .steps
        .iter()
        .flat_map(|step| step.effects.iter().cloned())
        .collect(),
    )
  }

  pub fn on(&self, step: u32) -> Result<Option<&[E]>, Never> {
    let Ok(position) = index(step);

    Ok(
      self
        .steps
        .get(position)
        .map(|recorded| recorded.effects.as_slice()),
    )
  }
}

pub type Transcript<M> = Result<
  Trace<
    <M as MultiEffectMachine>::State,
    <M as MultiEffectMachine>::Request,
    <M as MultiEffectMachine>::Effect,
  >,
  Never,
>;

pub fn run<M: MultiEffectMachine<Request: Clone>>(
  input: &M::Input,
  requests: &[M::Request],
) -> Transcript<M> {
  let Ok(mut effects) = Queue::unbounded();
  let Ok(state) = M::initialize(input, None, &mut effects);
  let Ok(initialized) = effects.take_all();

  trace::<M>(state, initialized, requests)
}

pub fn run_from<M: MultiEffectMachine<Request: Clone>>(
  from: M::State,
  requests: &[M::Request],
) -> Transcript<M> {
  trace::<M>(from, Vec::new(), requests)
}

fn trace<M: MultiEffectMachine<Request: Clone>>(
  mut state: M::State,
  initialized: Vec<M::Effect>,
  requests: &[M::Request],
) -> Transcript<M> {
  let Ok(mut effects) = Queue::unbounded();
  let mut steps = Vec::new();

  for request in requests {
    let Ok(next) = M::handle(state, request.clone(), &mut effects);
    let Ok(decided) = effects.take_all();

    state = next;
    steps.push(Step {
      request: request.clone(),
      effects: decided,
    });
  }

  Ok(Trace {
    state,
    initialized,
    steps,
  })
}
