use console_core_iteration::reject::*;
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
  Refresh(Option<i64>),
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
    let Ok((next_state, effect)) = answer(state, request);

    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

fn answer(state: State, request: Request) -> Result<(State, Option<Work>), Never> {
  match state {
    State::Current(current) => steady(current, request),
    State::Modified(current) => modified(current, request),
    State::Blocked => blocked(request),
  }
}

fn blocked(request: Request) -> Result<(State, Option<Work>), Never> {
  let effect = match request {
    Request::Blocked | Request::OutputsChanged | Request::Committed => None,
    Request::Refresh(_) | Request::Resolved(_) => Some(Work::Stop),
  };

  Ok((State::Blocked, effect))
}

fn steady(current: Temperature, request: Request) -> Result<(State, Option<Work>), Never> {
  let state = State::Current(current);

  match request {
    Request::Blocked => Ok((State::Blocked, None)),
    Request::OutputsChanged => Ok((State::Modified(current), None)),
    Request::Refresh(None) | Request::Committed => Ok((state, None)),
    Request::Refresh(Some(now)) => Ok((state, Some(Work::Resolve(now)))),
    Request::Resolved(next) => resolved(current, next),
  }
}

fn resolved(current: Temperature, next: Temperature) -> Result<(State, Option<Work>), Never> {
  Ok(
    match Some(next).reject(|temperature| *temperature == current) {
      Some(changed) => (State::Modified(changed), Some(Work::Commit(changed))),
      None => (State::Current(current), None),
    },
  )
}

fn modified(current: Temperature, request: Request) -> Result<(State, Option<Work>), Never> {
  let state = State::Modified(current);

  Ok(match request {
    Request::Blocked => (State::Blocked, None),
    Request::Committed => (State::Current(current), None),
    Request::Refresh(tick) => (state, Some(tick.map_or(Work::Commit(current), Work::Resolve))),
    Request::Resolved(next) => (State::Modified(next), Some(Work::Commit(next))),
    Request::OutputsChanged => (state, None),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_clock_tick_resolves_the_temperature_before_committing() {
    let current = Temperature::Neutral;
    let Ok(tick) = Transforms::handle(State::Modified(current), Request::Refresh(Some(42)));
    assert_eq!(tick.effect, Some(Work::Resolve(42)));
    let Ok(reapply) = Transforms::handle(tick.state, Request::Refresh(None));
    assert_eq!(reapply.effect, Some(Work::Commit(current)));
    let Ok(done) = Transforms::handle(reapply.state, Request::Committed);
    assert_eq!(done.state, State::Current(current));
    let Ok(idle) = Transforms::handle(done.state, Request::Refresh(None));
    assert_eq!(idle.effect, None);
  }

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
    let Ok(next) = Transforms::handle(late.state, Request::Refresh(None));
    assert_eq!(next.effect, Some(Work::Stop));
  }
}
