use super::{Check, Event, Verification};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
  Unavailable,
  Ready(u64),
  Pending(Check, u64),
}

pub(super) enum Request {
  Enroll,
  Scan,
  Cancel,
  Result(u64, Verification),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Start(Check, u64),
  Release(Option<Event>),
  Report(Event),
}

pub(super) struct Fingerprint;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Start(..) => &[Service::FileSystem, Service::Process],
      Self::Release(_) => &[Service::Process],
      Self::Report(_) => &[],
    })
  }
}

impl SingleEffectMachine for Fingerprint {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::Unavailable,
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (next_state, effect) = match (state, request) {
      (State::Unavailable, Request::Enroll) => (
        State::Pending(Check::Enrollment, 0),
        Some(Work::Start(Check::Enrollment, 0)),
      ),
      (State::Unavailable, Request::Scan) => (state, Some(Work::Report(Event::Denied))),
      (State::Ready(last), Request::Scan) => {
        let id = last.wrapping_add(1);
        (
          State::Pending(Check::Verification, id),
          Some(Work::Start(Check::Verification, id)),
        )
      }
      (State::Pending(Check::Verification, id), Request::Cancel) => {
        (State::Ready(id), Some(Work::Release(None)))
      }
      (State::Pending(kind, id), Request::Result(reply, result)) => {
        match id.cmp(&reply) {
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            return Ok(SingleTransition {
              state,
              effect: None,
            });
          }
          std::cmp::Ordering::Equal => {}
        }

        match (kind, result) {
          (_, Verification::Pending) => (state, None),
          (Check::Enrollment, Verification::Accepted) => (
            State::Ready(id),
            Some(Work::Release(Some(Event::Available))),
          ),
          (Check::Enrollment, Verification::Denied) => {
            (State::Unavailable, Some(Work::Release(None)))
          }
          (Check::Verification, Verification::Accepted) => {
            (State::Ready(id), Some(Work::Release(Some(Event::Accepted))))
          }
          (Check::Verification, Verification::Denied) => {
            (State::Ready(id), Some(Work::Release(Some(Event::Denied))))
          }
        }
      }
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
  fn cancelled_success_does_not_authorize_a_new_scan() {
    let Ok(first) = Fingerprint::handle(State::Ready(0), Request::Scan);
    let Ok(cancelled) = Fingerprint::handle(first.state, Request::Cancel);
    let Ok(second) = Fingerprint::handle(cancelled.state, Request::Scan);
    let Ok(late) = Fingerprint::handle(second.state, Request::Result(1, Verification::Accepted));
    assert_eq!(late.state, second.state);
    assert_eq!(late.effect, None);
    let Ok(current) = Fingerprint::handle(late.state, Request::Result(2, Verification::Accepted));
    assert_eq!(current.effect, Some(Work::Release(Some(Event::Accepted))));
  }
}
