use super::{ASKING, Band, Duration, Moved};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Watching(Option<Band>),
  Applying { previous: Option<Band>, band: Band },
}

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
      state: State::Watching(*input),
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (next_state, effect) = match (state, request) {
      (State::Watching(previous), Request::Observed(band)) => {
        let Ok(step) = watched(state, previous, band);

        step
      }
      (State::Applying { band, .. }, Request::Applied(Some(Moved::Yes))) => {
        (State::Watching(Some(band)), None)
      }
      (State::Applying { previous, .. }, Request::Applied(Some(Moved::No) | None)) => {
        (State::Watching(previous), Some(Work::RetryAfter(ASKING)))
      }
      _ => (state, None),
    };
    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

fn watched(
  state: State,
  previous: Option<Band>,
  band: Band,
) -> Result<(State, Option<Work>), Never> {
  Ok(match previous.cmp(&Some(band)) {
    std::cmp::Ordering::Equal => (state, None),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      (State::Applying { previous, band }, Some(Work::Apply(band)))
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_rejected_level_retries_after_the_poll_interval() {
    let previous = State::Watching(Some(Band(1)));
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
