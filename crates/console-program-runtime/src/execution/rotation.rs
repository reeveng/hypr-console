//! Keep initialization ordered. Once opened, give the platform inbox and
//! the clock a regular opportunity even under a self-sustaining reply load.
//! A probe never waits for a new event or discards an immediate reply.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

const BURST: u8 = 32;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub(super) enum Rotation {
  #[default]
  Opening,
  Serving(u8),
  Callbacks(u8),
  CheckingTimers,
}

pub(super) enum Request {
  Opened,
  Next,
  Callback,
  Idle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Probe {
  Inbox,
  Timers,
}

impl EffectDependencies for Probe {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Inbox => &[Service::Events],
      Self::Timers => &[Service::Clock],
    })
  }
}

#[doc = "Owner = Each execution owns its source rotation and pending reply queue."]
#[doc = "Lifetime = 1 program run. Finish drops the rotation with its queue."]
#[doc = "Cost = 32 ordinary turns followed by 1 inbox probe and 1 timer probe."]
#[doc = "Failure = An empty probe falls through to normal delivery. A provider failure ends the scope."]
#[doc = "Recovery = A new execution drains its own initialization replies first."]
#[doc = "Late events = A second Opened cannot postpone a probe. Fork replies still require their live invocation."]
#[doc = "Authorize Initialize by program driver -> none"]
#[doc = "Authorize Opened by program driver -> none"]
#[doc = "Authorize Next by admitted turn -> Inbox, Timers"]
#[doc = "Authorize Callback by pending timer batch -> Inbox"]
#[doc = "Authorize Idle by empty queue -> none"]
impl SingleEffectMachine for Rotation {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Probe;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Probe>, Never> {
    Ok(SingleTransition {
      state: Self::Opening,
      effect: None,
    })
  }

  fn handle(current: Self, request: Request) -> Result<SingleTransition<Self, Probe>, Never> {
    let (state, effect) = match (current, request) {
      (Self::Opening, Request::Opened) => (Self::Serving(BURST), None),
      (Self::Opening, _) | (_, Request::Opened) => (current, None),
      (_, Request::Idle) => (Self::Serving(BURST), None),
      (_, Request::Next) => return current.reply(),
      (_, Request::Callback) => return current.callback(),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Rotation {
  fn reply(self) -> Result<SingleTransition<Self, Probe>, Never> {
    let (state, effect) = match self {
      Self::Serving(0) => (Self::CheckingTimers, Some(Probe::Inbox)),
      Self::Serving(left) => (Self::Serving(left.within_limits_subtract(1)), None),
      Self::CheckingTimers => (Self::Serving(BURST), Some(Probe::Timers)),
      Self::Callbacks(_) => (Self::Serving(BURST.within_limits_subtract(1)), None),
      Self::Opening => (self, None),
    };
    Ok(SingleTransition { state, effect })
  }

  fn callback(self) -> Result<SingleTransition<Self, Probe>, Never> {
    let (state, effect) = match self {
      Self::Serving(0) | Self::Callbacks(0) => (Self::Callbacks(BURST), Some(Probe::Inbox)),
      Self::Serving(left) | Self::Callbacks(left) => {
        (Self::Callbacks(left.within_limits_subtract(1)), None)
      }
      Self::CheckingTimers => (Self::Callbacks(BURST), None),
      Self::Opening => (self, None),
    };
    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn opening_is_ordered_and_repeated_open_cannot_reset_an_issued_turn() {
    let mut rotation = Rotation::default();

    for _ in 0..=BURST {
      assert_eq!(rotation.observe(Request::Next), Ok(None));
    }

    assert_eq!(rotation.observe(Request::Opened), Ok(None));

    for _ in 0..2 {
      for _ in 0..BURST {
        assert_eq!(rotation.observe(Request::Next), Ok(None));
      }

      assert_eq!(rotation.observe(Request::Opened), Ok(None));
      assert_eq!(rotation.observe(Request::Next), Ok(Some(Probe::Inbox)));
      assert_eq!(rotation.observe(Request::Opened), Ok(None));
      assert_eq!(rotation.observe(Request::Next), Ok(Some(Probe::Timers)));
    }
  }
}
