//! Own the fence lifecycle for a single reusable Vulkan command buffer.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Submission {
  #[default]
  Idle,
  InFlight,
  Lost,
}

pub(super) enum Request {
  Check,
  Finish,
  Queued(Completion),
  Drain,
  Observed(Observation),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Completion {
  Deferred,
  Bounded,
  Blocking,
}

pub(super) enum Observation {
  Pending,
  Complete,
  DeviceLost,
}

impl From<bool> for Observation {
  fn from(signaled: bool) -> Self {
    match signaled {
      true => Self::Complete,
      false => Self::Pending,
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum FenceAction {
  Probe,
  Wait(Completion),
  Drain,
}

impl EffectDependencies for FenceAction {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

impl Submission {
  pub(super) fn request(&mut self, request: Request) -> Result<Option<FenceAction>, Never> {
    let Ok(SingleTransition { state, effect }) = Self::handle(*self, request);
    *self = state;

    Ok(effect)
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = The Vulkan queue owner holds the fence and submitted resources."]
#[doc = "Lifetime = 1 in-flight submission through completion or device loss"]
#[doc = "Cost = 1 fence and at most one fence action per request"]
#[doc = "Failure = Device loss makes the submission unusable and pending observations retain ownership."]
#[doc = "Recovery = Only completed work returns to idle for reuse."]
#[doc = "Late events = Completion while idle or lost cannot authorize new work."]
#[doc = "Authorize Initialize by queue owner -> none"]
#[doc = "Authorize Queued by queue submitter -> Wait"]
#[doc = "Authorize Check by fence owner -> Probe"]
#[doc = "Authorize Finish by display owner -> Wait"]
#[doc = "Authorize Drain by fence owner -> Drain"]
#[doc = "Authorize Observed by fence driver -> none"]
impl SingleEffectMachine for Submission {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = FenceAction;

  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, FenceAction>, Never> {
    let state = match previous {
      Some(state) => state,
      None => Self::Idle,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<SingleTransition<Self, FenceAction>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Idle, Request::Queued(Completion::Deferred)) => (Self::InFlight, None),
      (Self::Idle, Request::Queued(completion)) => {
        (Self::InFlight, Some(FenceAction::Wait(completion)))
      }
      (Self::InFlight, Request::Check) => (Self::InFlight, Some(FenceAction::Probe)),
      (Self::InFlight, Request::Finish) => {
        (Self::InFlight, Some(FenceAction::Wait(Completion::Bounded)))
      }
      (Self::InFlight, Request::Drain) => (Self::InFlight, Some(FenceAction::Drain)),
      (Self::InFlight, Request::Observed(Observation::Complete)) => (Self::Idle, None),
      (_, Request::Observed(Observation::DeviceLost)) => (Self::Lost, None),
      (unchanged, Request::Observed(Observation::Pending))
      | (unchanged @ (Self::Idle | Self::Lost), Request::Observed(Observation::Complete))
      | (
        unchanged @ (Self::Idle | Self::Lost),
        Request::Check | Request::Drain | Request::Finish,
      )
      | (unchanged @ (Self::InFlight | Self::Lost), Request::Queued(_)) => (unchanged, None),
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
  fn deferred_work_only_probes_on_a_later_turn() {
    let mut state = Submission::default();
    assert_eq!(
      state.request(Request::Queued(Completion::Deferred)),
      Ok(None)
    );
    assert_eq!(state, Submission::InFlight);
    assert_eq!(state.request(Request::Check), Ok(Some(FenceAction::Probe)));
    let Ok(_) = state.request(Request::Observed(Observation::Pending));
    assert_eq!(state, Submission::InFlight);
    let Ok(_) = state.request(Request::Observed(Observation::Complete));
    assert_eq!(state, Submission::Idle);
  }

  #[test]
  fn a_timed_out_batch_keeps_the_fence_until_it_signals() {
    let mut state = Submission::default();
    let Ok(initial) = state.request(Request::Check);
    assert_eq!(initial, None);

    let Ok(wait) = state.request(Request::Queued(Completion::Bounded));
    assert_eq!(wait, Some(FenceAction::Wait(Completion::Bounded)));
    let Ok(_still_running) = state.request(Request::Observed(Observation::Pending));
    assert_eq!(state, Submission::InFlight);

    let Ok(repeated_queue) = state.request(Request::Queued(Completion::Bounded));
    assert_eq!(repeated_queue, None);
    let Ok(probe) = state.request(Request::Check);
    assert_eq!(probe, Some(FenceAction::Probe));

    let Ok(_completed) = state.request(Request::Observed(Observation::Complete));
    assert_eq!(state, Submission::Idle);
    let Ok(next) = state.request(Request::Queued(Completion::Blocking));
    assert_eq!(next, Some(FenceAction::Wait(Completion::Blocking)));
  }

  #[test]
  fn a_lost_device_cannot_queue_another_batch() {
    let mut state = Submission::default();
    let Ok(_wait) = state.request(Request::Queued(Completion::Blocking));
    let Ok(drain) = state.request(Request::Drain);
    assert_eq!(drain, Some(FenceAction::Drain));
    let Ok(_lost) = state.request(Request::Observed(Observation::DeviceLost));
    assert_eq!(state, Submission::Lost);

    let Ok(_stale) = state.request(Request::Observed(Observation::Complete));
    let Ok(next) = state.request(Request::Queued(Completion::Bounded));
    assert_eq!(next, None);
    assert_eq!(state, Submission::Lost);
  }
}
