use super::Duration;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Both,
  NeedNumber,
  NeedManager(u16),
  Ready(u16),
  TimedOut,
  UnexpectedClient,
}

#[derive(Clone, Copy)]
pub(super) enum Request {
  Time(Duration),
  Polled(Duration),
  Number(u16),
  ManagerReady,
  Client,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  PollBoth,
  PollManager,
}

pub(super) struct Startup;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display, Service::Clock, Service::Events])
  }
}

impl SingleEffectMachine for Startup {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::Both,
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (next_state, effect) = match (state, request) {
      (State::TimedOut | State::UnexpectedClient, _) => (state, None),
      (_, Request::Client) => (State::UnexpectedClient, None),
      (State::Ready(_), _) => (state, None),
      (_, Request::Time(elapsed) | Request::Polled(elapsed)) => {
        match elapsed.cmp(&Duration::from_secs(3)) {
          std::cmp::Ordering::Less => match (state, request) {
            (State::Both | State::NeedNumber, Request::Time(_)) => (state, Some(Work::PollBoth)),
            (State::NeedManager(_), Request::Time(_)) => (state, Some(Work::PollManager)),
            _ => (state, None),
          },
          std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => (State::TimedOut, None),
        }
      }
      (State::Both, Request::ManagerReady) => (State::NeedNumber, None),
      (State::Both, Request::Number(id)) => (State::NeedManager(id), None),
      (State::NeedNumber, Request::Number(id))
      | (State::NeedManager(id), Request::ManagerReady) => (State::Ready(id), None),
      _ => (state, None),
    };
    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn readiness_requires_both_replies_before_timeout() {
    for sequence in [
      [Request::ManagerReady, Request::Number(7)],
      [Request::Number(7), Request::ManagerReady],
    ] {
      let mut state = State::Both;

      for reply in sequence {
        let Ok(turn) = Startup::handle(state, reply);
        state = turn.state;
      }

      assert_eq!(state, State::Ready(7));
    }

    let Ok(expired) = Startup::handle(
      State::NeedManager(7),
      Request::Polled(Duration::from_secs(3)),
    );
    let Ok(late) = Startup::handle(expired.state, Request::ManagerReady);
    assert_eq!(late.state, State::TimedOut);
  }
}
