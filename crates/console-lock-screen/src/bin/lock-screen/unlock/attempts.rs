use super::{Method, Verification};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Attempt {
  Idle,
  Current,
  Abandoned,
}

#[derive(Clone, Copy)]
pub(super) struct State {
  pub method: Method,
  pub attempt: Attempt,
}

pub(super) enum Request {
  Select(Method),
  Submit,
  StartFailed,
  Result(Verification),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Reset,
  Verify,
  Finished(Option<Verification>),
}

pub(super) struct Attempts;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Reset | Self::Verify => &[Service::Process],
      Self::Finished(_) => &[],
    })
  }
}

impl SingleEffectMachine for Attempts {
  type Input = Method;
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    input: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State {
        method: *input,
        attempt: Attempt::Idle,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let effect = match request {
      Request::Select(method) => match super::Equality::from(method == state.method) {
        super::Equality::Equal => None,
        super::Equality::Unequal => {
          state.attempt = match state.attempt {
            Attempt::Idle => Attempt::Idle,
            Attempt::Current | Attempt::Abandoned => Attempt::Abandoned,
          };
          state.method = method;
          Some(Work::Reset)
        }
      },
      Request::Submit => match (state.method, state.attempt) {
        (Method::Password, Attempt::Idle) => {
          state.attempt = Attempt::Current;
          Some(Work::Verify)
        }
        _ => None,
      },
      Request::StartFailed => {
        state.attempt = Attempt::Idle;
        None
      }
      Request::Result(Verification::Pending) => None,
      Request::Result(result) => match std::mem::replace(&mut state.attempt, Attempt::Idle) {
        Attempt::Idle => None,
        Attempt::Current => Some(Work::Finished(Some(result))),
        Attempt::Abandoned => Some(Work::Finished(None)),
      },
    };
    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn returning_to_password_does_not_restore_an_abandoned_attempt() {
    let Ok(initial) = Attempts::initialize(&Method::Password, None);
    let Ok(first) = Attempts::handle(initial.state, Request::Submit);
    let Ok(away) = Attempts::handle(first.state, Request::Select(Method::Pattern));
    let Ok(back) = Attempts::handle(away.state, Request::Select(Method::Password));
    let Ok(again) = Attempts::handle(back.state, Request::Submit);
    assert_eq!(again.effect, None);
    let Ok(late) = Attempts::handle(again.state, Request::Result(Verification::Accepted));
    assert_eq!(late.effect, Some(Work::Finished(None)));
    assert_eq!(late.state.attempt, Attempt::Idle);
  }
}
