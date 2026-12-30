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
  Scan,
  Cancel,
  Result { id: u64, verification: Verification },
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

#[doc = "Owner = the login verifier"]
#[doc = "Lifetime = 1 verifier for a single account"]
#[doc = "Cost = 1 enrollment or verification worker at a time"]
#[doc = "Failure = a failed worker denies verification or leaves the reader unavailable"]
#[doc = "Recovery = cancel verification to release the worker before another scan"]
#[doc = "Late events = only the pending worker ID can complete a check"]
#[doc = "Authorize Initialize by the login verifier -> Start"]
#[doc = "Authorize Scan by the greeter -> Start, Report"]
#[doc = "Authorize Cancel by the greeter -> Release"]
#[doc = "Authorize Result by the worker for the pending check -> Release"]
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
      state: State::Pending(Check::Enrollment, 0),
      effect: Some(Work::Start(Check::Enrollment, 0)),
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    match request {
      Request::Scan => state.scan(),
      Request::Cancel => state.cancel(),
      Request::Result { id, verification } => state.receive(id, verification),
    }
  }
}

type Turn = SingleTransition<State, Work>;

impl State {
  fn scan(self) -> Result<Turn, Never> {
    match self {
      State::Unavailable => Ok(Turn {
        state: self,
        effect: Some(Work::Report(Event::Denied)),
      }),
      State::Pending(..) => Ok(Turn {
        state: self,
        effect: None,
      }),
      State::Ready(last) => match last.checked_add(1) {
        Some(id) => Ok(Turn {
          state: State::Pending(Check::Verification, id),
          effect: Some(Work::Start(Check::Verification, id)),
        }),
        None => Ok(Turn {
          state: State::Unavailable,
          effect: Some(Work::Report(Event::Denied)),
        }),
      },
    }
  }

  fn cancel(self) -> Result<Turn, Never> {
    match self {
      State::Pending(Check::Verification, id) => Ok(Turn {
        state: State::Ready(id),
        effect: Some(Work::Release(None)),
      }),
      State::Pending(Check::Enrollment, _) | State::Ready(_) | State::Unavailable => Ok(Turn {
        state: self,
        effect: None,
      }),
    }
  }

  fn receive(self, reply: u64, result: Verification) -> Result<Turn, Never> {
    let (kind, id) = match self {
      State::Pending(kind, id) => (kind, id),
      State::Unavailable | State::Ready(_) => {
        return Ok(Turn {
          state: self,
          effect: None,
        });
      }
    };

    match id.cmp(&reply) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ok(Turn {
        state: self,
        effect: None,
      }),
      std::cmp::Ordering::Equal => Self::complete(kind, id, result),
    }
  }

  fn complete(kind: Check, id: u64, result: Verification) -> Result<Turn, Never> {
    let (state, event) = match (kind, result) {
      (_, Verification::Pending) => {
        return Ok(Turn {
          state: State::Pending(kind, id),
          effect: None,
        });
      }
      (Check::Enrollment, Verification::Accepted) => (State::Ready(id), Some(Event::Available)),
      (Check::Enrollment, Verification::Denied) => (State::Unavailable, None),
      (Check::Verification, Verification::Accepted) => (State::Ready(id), Some(Event::Accepted)),
      (Check::Verification, Verification::Denied) => (State::Ready(id), Some(Event::Denied)),
    };

    Ok(Turn {
      state,
      effect: Some(Work::Release(event)),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn initialization_starts_only_the_enrollment_check() {
    let Ok(initial) = Fingerprint::initialize(&(), None);
    assert_eq!(initial.effect, Some(Work::Start(Check::Enrollment, 0)));
    let Ok(ignored) = Fingerprint::handle(initial.state, Request::Scan);
    assert_eq!(ignored.effect, None);
    let Ok(enrolled) = Fingerprint::handle(
      ignored.state,
      Request::Result {
        id: 0,
        verification: Verification::Accepted,
      },
    );
    assert_eq!(enrolled.effect, Some(Work::Release(Some(Event::Available))));
    assert_eq!(enrolled.state, State::Ready(0));
  }

  #[test]
  fn exhausted_scan_ids_cannot_reuse_the_enrollment_id() {
    let Ok(scan) = Fingerprint::handle(State::Ready(u64::MAX), Request::Scan);
    assert_eq!(scan.state, State::Unavailable);
    assert_eq!(scan.effect, Some(Work::Report(Event::Denied)));
  }

  #[test]
  fn cancelled_success_does_not_authorize_a_new_scan() {
    let Ok(first) = Fingerprint::handle(State::Ready(0), Request::Scan);
    let Ok(cancelled) = Fingerprint::handle(first.state, Request::Cancel);
    let Ok(second) = Fingerprint::handle(cancelled.state, Request::Scan);
    let Ok(late) = Fingerprint::handle(
      second.state,
      Request::Result {
        id: 1,
        verification: Verification::Accepted,
      },
    );
    assert_eq!(late.state, second.state);
    assert_eq!(late.effect, None);
    let Ok(current) = Fingerprint::handle(
      late.state,
      Request::Result {
        id: 2,
        verification: Verification::Accepted,
      },
    );
    assert_eq!(current.effect, Some(Work::Release(Some(Event::Accepted))));
  }
}
