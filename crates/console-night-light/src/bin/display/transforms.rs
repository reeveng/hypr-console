use super::Temperature;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Modified(Temperature),
  Current(Temperature),
  Blocked,
}

pub(super) enum Request {
  OutputsChanged,
  Blocked,
  Tick(i64),
  Refresh,
  Resolved(Temperature),
  Committed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Resolve(i64),
  Commit(Temperature),
  Stop,
}

pub(super) struct Transforms;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::Resolve(_) => &[Service::Configuration, Service::FileSystem],
      Work::Commit(_) => &[Service::Display, Service::Compositor],
      Work::Stop => &[],
    })
  }
}

impl SingleEffectMachine for Transforms {
  type Input = Temperature;
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    input: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::Modified(*input),
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (next_state, effect) = match (state, request) {
      (_, Request::Blocked) => (State::Blocked, None),
      (State::Blocked, Request::OutputsChanged | Request::Committed) => (state, None),
      (State::Blocked, _) => (state, Some(Work::Stop)),
      (_, Request::Tick(now)) => (state, Some(Work::Resolve(now))),
      (State::Current(current), Request::Resolved(next)) => {
        match Some(next).filter(|temperature| *temperature != current) {
          Some(changed) => (State::Modified(changed), Some(Work::Commit(changed))),
          None => (state, None),
        }
      }
      (_, Request::Resolved(next)) => (State::Modified(next), Some(Work::Commit(next))),
      (State::Modified(current), Request::Refresh) => (state, Some(Work::Commit(current))),
      (State::Current(current), Request::OutputsChanged) => (State::Modified(current), None),
      (State::Modified(current), Request::Committed) => (State::Current(current), None),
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
  fn hotplug_resends_an_unchanged_temperature_but_blocked_outputs_stay_blocked() {
    let current = Temperature::Neutral;
    let Ok(steady) = Transforms::handle(State::Current(current), Request::Resolved(current));
    assert_eq!(steady.effect, None);
    let Ok(hotplug) = Transforms::handle(steady.state, Request::OutputsChanged);
    let Ok(refresh) = Transforms::handle(hotplug.state, Request::Resolved(current));
    assert_eq!(refresh.effect, Some(Work::Commit(current)));
    let Ok(blocked) = Transforms::handle(refresh.state, Request::Blocked);
    let Ok(late) = Transforms::handle(blocked.state, Request::Committed);
    let Ok(next) = Transforms::handle(late.state, Request::Refresh);
    assert_eq!(next.effect, Some(Work::Stop));
  }
}
