//! A tab must dispose of any context it acquired, even if attaching fails.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub(super) struct Lifecycle;

pub(super) enum State {
  Closed,
  Creating,
  Attaching(String),
  Open(String),
  Disposing,
}

impl State {
  #[must_use]
  pub(super) fn id(&self) -> core::result::Result<Option<&str>, console_core_never::Never> {
    Ok(match self {
      Self::Open(id) => Some(id),
      Self::Closed | Self::Creating | Self::Attaching(_) | Self::Disposing => None,
    })
  }
}

pub(super) enum Request {
  Open,
  Created(String),
  Attached,
  Close,
  Disposed,
}

pub(super) enum Effect {
  Create,
  Attach(String),
  Dispose(String),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}

#[doc = "Owner = browser context owner"]
#[doc = "Lifetime = 1 context through disposal"]
#[doc = "Cost = 1 DevTools command per turn"]
#[doc = "Failure = Close an incompletely attached context"]
#[doc = "Recovery = Create a fresh context after disposal"]
#[doc = "Late events = Ignore events outside their phase"]
#[doc = "Authorize Initialize by browser host -> none"]
#[doc = "Authorize Attached by browser transport -> none"]
#[doc = "Authorize Close by context owner -> Dispose"]
#[doc = "Authorize Created by browser transport -> Attach"]
#[doc = "Authorize Disposed by browser transport -> none"]
#[doc = "Authorize Open by context owner -> Create"]
impl SingleEffectMachine for Lifecycle {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Closed,
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, request) {
      (State::Closed, Request::Open) => (State::Creating, Some(Effect::Create)),
      (State::Creating, Request::Created(id)) => {
        (State::Attaching(id.clone()), Some(Effect::Attach(id)))
      }
      (State::Attaching(id), Request::Attached) => (State::Open(id), None),
      (current, other) => return Self::closing(current, other),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Lifecycle {
  fn closing(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    let (next, effect) = match (state, request) {
      (State::Attaching(id) | State::Open(id), Request::Close) => {
        (State::Disposing, Some(Effect::Dispose(id)))
      }
      (State::Disposing, Request::Disposed) => (State::Closed, None),
      (unchanged, _) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[must_use]
  fn attaching() -> core::result::Result<State, console_core_never::Never> {
    let Ok(start) = Lifecycle::initialize(&(), None);
    let Ok(create) = Lifecycle::handle(start.state, Request::Open);
    assert!(matches!(create.effect, Some(Effect::Create)));
    let Ok(attach) = Lifecycle::handle(create.state, Request::Created("private".to_owned()));
    assert!(matches!(attach.effect, Some(Effect::Attach(id)) if id == "private"));

    Ok(attach.state)
  }

  #[test]
  fn closing_disposes_only_the_owned_context() {
    let Ok(pending) = attaching();
    let Ok(open) = Lifecycle::handle(pending, Request::Attached);
    let Ok(open_id) = open.state.id();
    assert_eq!(open_id, Some("private"));
    let Ok(close) = Lifecycle::handle(open.state, Request::Close);
    assert!(matches!(close.effect, Some(Effect::Dispose(id)) if id == "private"));
    let Ok(closed) = Lifecycle::handle(close.state, Request::Disposed);
    assert!(matches!(closed.state, State::Closed));
  }

  #[test]
  fn a_failed_attach_still_disposes_the_context() {
    let Ok(pending) = attaching();
    let Ok(failed) = Lifecycle::handle(pending, Request::Close);
    assert!(matches!(failed.effect, Some(Effect::Dispose(id)) if id == "private"));
  }
}
