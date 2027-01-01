//! Finite safety checks over a deterministic transition and a fixed action alphabet.
//! Use the production transition inside the step and check the emitted effects
//! before returning the next state. State equality must include every fact that
//! can affect a future decision. A proof covers only the supplied model.

use console_core_state_machine_contract::{SingleEffectMachine, SingleTransition};

#[cfg(feature = "alloc")]
mod search;
#[cfg(feature = "alloc")]
pub use search::*;

#[doc = "Validate initialization and each transition independently of the search strategy."]
pub trait Model {
  type State;
  type Action;
  type Fault;

  fn initial(&self) -> Result<Self::State, Self::Fault>;

  fn step(&self, state: &Self::State, action: &Self::Action) -> Result<Self::State, Self::Fault>;
}

#[doc = "Check a single-effect machine directly, without allocating an effect queue."]
#[doc = "The first argument to the check is absent only during initialization."]
pub struct SingleContract<'a, M: SingleEffectMachine, Check> {
  pub input: &'a M::Input,
  pub check: Check,
}

impl<M, Check, Fault> Model for SingleContract<'_, M, Check>
where
  M: SingleEffectMachine<State: Clone, Request: Clone>,
  Check: Fn(
    Option<(&M::State, &M::Request)>,
    &SingleTransition<M::State, M::Effect>,
  ) -> Result<(), Fault>,
{
  type State = M::State;
  type Action = M::Request;
  type Fault = Fault;

  fn initial(&self) -> Result<M::State, Fault> {
    let Ok(turn) = M::initialize(self.input, None);
    (self.check)(None, &turn)?;
    Ok(turn.state)
  }

  fn step(&self, before: &M::State, action: &M::Request) -> Result<M::State, Fault> {
    let Ok(turn) = M::handle(before.clone(), action.clone());
    (self.check)(Some((before, action)), &turn)?;
    Ok(turn.state)
  }
}

pub fn replay<M: Model>(model: &M, trace: &[M::Action]) -> Result<M::State, M::Fault> {
  run_actions(model, trace)
}

fn run_actions<'a, M: Model<Action: 'a>>(
  model: &M,
  trace: impl IntoIterator<Item = &'a M::Action>,
) -> Result<M::State, M::Fault> {
  let mut state = model.initial()?;

  for action in trace {
    let next = model.step(&state, action)?;
    state = next;
  }

  Ok(state)
}
