//! One synchronous panel write per round. Its result returns before the next
//! sensor poll, so the round itself scopes the confirmation.

use super::{ASKING, Band, Duration, Moved};
use console_core_state_machine::confirmed::{self, Confirmed, Outcome};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub(super) type State = confirmed::State<(), Band>;
type Setting = Confirmed<(), Band, Work>;

pub(super) enum Request {
  Observed(Band),
  Applied(Option<Moved>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Apply(Band),
  RetryAfter(Duration),
}

pub(super) struct FollowingLight;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::Apply(_) => &[Service::FileSystem, Service::Display],
      Work::RetryAfter(_) => &[Service::Clock],
    })
  }
}

#[doc = "Owner = Adaptive brightness controller"]
#[doc = "Lifetime = 1 sensor loop"]
#[doc = "Cost = 1 synchronous display write per poll"]
#[doc = "Failure = Keep the previous brightness until a write succeeds."]
#[doc = "Recovery = Wait for the polling interval after a rejected or missing result."]
#[doc = "Late events = A write finishes within its poll and only a pending write schedules a retry."]
#[doc = "Authorize Initialize by brightness driver -> none"]
#[doc = "Authorize Observed by light sensor -> Apply"]
#[doc = "Authorize Applied by display driver -> RetryAfter"]
impl SingleEffectMachine for FollowingLight {
  type Input = Option<Band>;
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    input: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: input.map_or(State::Unknown, State::Current),
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    match request {
      Request::Observed(band) => {
        let work = Tagged {
          id: (),
          value: Work::Apply(band),
        };
        let Ok(next) = Setting::handle(state, confirmed::Request::Offer { key: band, work });

        Ok(SingleTransition {
          state: next.state,
          effect: next.effect.map(|job| job.value),
        })
      }
      Request::Applied(result) => applied(state, result),
    }
  }
}

fn applied(
  mut state: State,
  result: Option<Moved>,
) -> Result<SingleTransition<State, Work>, Never> {
  let (outcome, effect) = match result {
    Some(Moved::Yes) => (Outcome::Applied, None),
    Some(Moved::No) | None => (Outcome::Rejected, Some(Work::RetryAfter(ASKING))),
  };
  let retry = match state {
    State::Applying { .. } => effect,
    State::Current(_) | State::Unknown | State::Invalidated(_) => None,
  };
  let Ok(_) = Setting::apply_to(&mut state, confirmed::Request::Finished { id: (), outcome });

  Ok(SingleTransition {
    state,
    effect: retry,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_rejected_level_retries_after_the_poll_interval() {
    let previous = State::Current(Band(1));
    let Ok(first) = FollowingLight::handle(previous, Request::Observed(Band(2)));
    let Ok(failed) = FollowingLight::handle(first.state, Request::Applied(Some(Moved::No)));
    assert_eq!(failed.state, previous);
    assert_eq!(failed.effect, Some(Work::RetryAfter(ASKING)));
    let Ok(retry) = FollowingLight::handle(failed.state, Request::Observed(Band(2)));
    assert_eq!(retry.effect, Some(Work::Apply(Band(2))));
    let Ok(done) = FollowingLight::handle(retry.state, Request::Applied(Some(Moved::Yes)));
    let Ok(steady) = FollowingLight::handle(done.state, Request::Observed(Band(2)));
    assert_eq!(steady.effect, None);
  }
}
