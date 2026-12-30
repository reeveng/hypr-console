//! A quiet replacement may still be connecting. Ask for a snapshot once,
//! then refresh on the first confirmed event even if subscribers reject it.
//! Only a confirmed connection starts a new outage reporting period.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Monitor {
  Waiting,
  Interrupted,
  Unconfirmed,
}

#[derive(Clone, Copy)]
pub(super) enum Observation {
  Lost,
  Idle,
  Connected,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Refresh,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Events])
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = source connection monitor"]
#[doc = "Lifetime = 1 connection observation"]
#[doc = "Cost = 1 refresh per change"]
#[doc = "Failure = Mark a lost source interrupted"]
#[doc = "Recovery = Refresh on reconnect or first idle observation"]
#[doc = "Late events = Repeated loss does not repeat the refresh"]
#[doc = "Authorize Initialize by source driver -> none"]
#[doc = "Authorize Connected by transport -> Refresh"]
#[doc = "Authorize Idle by poller -> Refresh"]
#[doc = "Authorize Lost by transport -> Refresh"]
impl SingleEffectMachine for Monitor {
  type State = Self;
  type Input = ();
  type Request = Observation;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Waiting,
      effect: None,
    })
  }

  fn handle(state: Self, request: Observation) -> Result<SingleTransition<Self, Work>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Waiting, Observation::Lost) => (Self::Interrupted, Some(Work::Refresh)),
      (Self::Interrupted, Observation::Idle) => (Self::Unconfirmed, Some(Work::Refresh)),
      (Self::Interrupted | Self::Unconfirmed, Observation::Connected) => {
        (Self::Waiting, Some(Work::Refresh))
      }
      (Self::Unconfirmed, Observation::Lost) => (Self::Interrupted, None),
      (Self::Waiting, Observation::Connected | Observation::Idle)
      | (Self::Interrupted, Observation::Lost)
      | (Self::Unconfirmed, Observation::Idle) => (state, None),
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

  #[test]
  fn silence_is_not_confirmation_and_a_late_connection_refreshes_once() {
    let Ok(initial) = Monitor::initialize(&(), None);
    let mut monitor = initial.state;
    assert_eq!(monitor.observe(Observation::Lost), Ok(Some(Work::Refresh)));
    assert_eq!(monitor.observe(Observation::Idle), Ok(Some(Work::Refresh)));
    assert_eq!(monitor.observe(Observation::Idle), Ok(None));
    assert_eq!(monitor.observe(Observation::Lost), Ok(None));
    assert_eq!(monitor.observe(Observation::Lost), Ok(None));
    assert_eq!(monitor.observe(Observation::Idle), Ok(Some(Work::Refresh)));
    assert_eq!(
      monitor.observe(Observation::Connected),
      Ok(Some(Work::Refresh))
    );
    assert_eq!(monitor.observe(Observation::Connected), Ok(None));
    assert_eq!(monitor, Monitor::Waiting);
  }
}
