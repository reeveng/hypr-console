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

#[doc = "Owner = Lock screen verification"]
#[doc = "Lifetime = 1 locked session"]
#[doc = "Cost = 1 password verifier at a time"]
#[doc = "Failure = A failed start returns the method to idle."]
#[doc = "Recovery = Switching methods resets the credential and abandons any outstanding attempt."]
#[doc = "Late events = Wait for the abandoned verifier to finish and discard its result."]
#[doc = "Authorize Initialize by lock host -> none"]
#[doc = "Authorize Select by method selector -> Reset"]
#[doc = "Authorize Submit by password editor -> Verify"]
#[doc = "Authorize StartFailed by verification driver -> none"]
#[doc = "Authorize Result by verification driver -> Finished"]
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
    let Ok(effect) = match request {
      Request::Select(method) => state.select(method),
      Request::Submit => state.submit(),
      Request::StartFailed => {
        state.attempt = Attempt::Idle;
        Ok(None)
      }
      Request::Result(Verification::Pending) => Ok(None),
      Request::Result(result) => state.finish(result),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl State {
  fn select(&mut self, method: Method) -> Result<Option<Work>, Never> {
    match super::Equality::from(method == self.method) {
      super::Equality::Equal => return Ok(None),
      super::Equality::Unequal => {}
    }

    self.attempt = match self.attempt {
      Attempt::Idle => Attempt::Idle,
      Attempt::Current | Attempt::Abandoned => Attempt::Abandoned,
    };
    self.method = method;
    Ok(Some(Work::Reset))
  }

  fn submit(&mut self) -> Result<Option<Work>, Never> {
    Ok(match (self.method, self.attempt) {
      (Method::Password, Attempt::Idle) => {
        self.attempt = Attempt::Current;
        Some(Work::Verify)
      }
      _ => None,
    })
  }

  fn finish(&mut self, result: Verification) -> Result<Option<Work>, Never> {
    Ok(match std::mem::replace(&mut self.attempt, Attempt::Idle) {
      Attempt::Idle => None,
      Attempt::Current => Some(Work::Finished(Some(result))),
      Attempt::Abandoned => Some(Work::Finished(None)),
    })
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
