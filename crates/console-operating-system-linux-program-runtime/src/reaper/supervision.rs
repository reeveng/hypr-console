//! One registration may replace a disconnected endpoint once. Only a
//! rejected send returns ownership of the reservation to this attempt.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Endpoint {
  Missing,
  Existing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Registration {
  Starting,
  Existing,
  Fresh,
  Transferred,
  Retained,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
  Started,
  Failed,
  Queued,
  Full,
  Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Work {
  Start,
  Submit,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Start => &[Service::Process, Service::Channels],
      Self::Submit => &[Service::Channels],
    })
  }
}

type Turn = SingleTransition<Registration, Work>;

#[doc = "Owner = The caller retains the reservation until the worker accepts it."]
#[doc = "Lifetime = 1 exclusive registration attempt"]
#[doc = "Cost = 1 worker start and at most two nonblocking sends"]
#[doc = "Failure = Release the reservation without spawning on refusal."]
#[doc = "Recovery = Replace a disconnected worker once using the returned reservation."]
#[doc = "Late events = A settled transfer or refusal cannot be reopened."]
#[doc = "Authorize Initialize by caller -> Start, Submit"]
#[doc = "Authorize Started by worker provider -> Submit"]
#[doc = "Authorize Failed by worker provider -> none"]
#[doc = "Authorize Queued by queue -> none"]
#[doc = "Authorize Full by queue -> none"]
#[doc = "Authorize Disconnected by queue -> Start"]
impl SingleEffectMachine for Registration {
  type Input = Endpoint;
  type State = Self;
  type Request = Event;
  type Effect = Work;

  fn initialize(endpoint: &Endpoint, _: Option<Self>) -> Result<Turn, Never> {
    let (state, work) = match endpoint {
      Endpoint::Missing => (Self::Starting, Work::Start),
      Endpoint::Existing => (Self::Existing, Work::Submit),
    };
    Ok(Turn {
      state,
      effect: Some(work),
    })
  }

  fn handle(state: Self, event: Event) -> Result<Turn, Never> {
    let (next, effect) = match (state, event) {
      (Self::Starting, Event::Started) => (Self::Fresh, Some(Work::Submit)),
      (Self::Existing, Event::Disconnected) => (Self::Starting, Some(Work::Start)),
      (Self::Existing | Self::Fresh, Event::Queued) => (Self::Transferred, None),
      (Self::Starting, Event::Failed)
      | (Self::Existing | Self::Fresh, Event::Full)
      | (Self::Fresh, Event::Disconnected) => (Self::Retained, None),
      (Self::Transferred | Self::Retained, _)
      | (Self::Starting, Event::Queued | Event::Full | Event::Disconnected)
      | (Self::Existing | Self::Fresh, Event::Started | Event::Failed) => (state, None),
    };
    Ok(Turn {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_lost_worker_gets_one_replacement_and_only_before_transfer() {
    for (event, expected) in [
      (Event::Queued, Registration::Transferred),
      (Event::Disconnected, Registration::Retained),
      (Event::Full, Registration::Retained),
    ] {
      let Ok(initial) = Registration::initialize(&Endpoint::Existing, None);
      assert_eq!(initial.effect, Some(Work::Submit));
      let mut state = initial.state;
      assert_eq!(state.observe(Event::Disconnected), Ok(Some(Work::Start)));
      assert_eq!(state.observe(Event::Started), Ok(Some(Work::Submit)));
      assert_eq!(state.observe(event), Ok(None));
      assert_eq!(state, expected);
      assert_eq!(state.observe(Event::Disconnected), Ok(None));
      assert_eq!(state, expected);
    }
  }

  #[test]
  fn a_failed_start_never_submits() {
    let Ok(initial) = Registration::initialize(&Endpoint::Missing, None);
    assert_eq!(initial.effect, Some(Work::Start));
    let mut state = initial.state;
    assert_eq!(state.observe(Event::Failed), Ok(None));
    assert_eq!(state, Registration::Retained);
  }
}
