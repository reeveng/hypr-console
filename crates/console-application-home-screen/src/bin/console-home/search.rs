//! A job owns its receiver. Join it before starting another so replies cannot cross between searches.

use super::{Discovery, SEARCHES, Search};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

#[derive(Default)]
pub(super) enum State<Job> {
  #[default]
  Idle,
  Starting,
  Running(Job),
  RefreshNeeded(Job),
}

pub(super) enum Request<Job> {
  Started(Option<Job>),
  Refresh,
  Result(Search),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work<Job> {
  Join(Job),
  Start(&'static [Discovery]),
}

impl<Job> EffectDependencies for Work<Job> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Join(_) => &[Service::Process],
      Self::Start(_) => &[Service::Process, Service::FileSystem, Service::Events],
    })
  }
}

#[doc = "Owner = the home screen owns the discovery worker"]
#[doc = "Lifetime = 1 turn per search event"]
#[doc = "Cost = 1 worker and one pending refresh"]
#[doc = "Failure = return to idle on start failure"]
#[doc = "Recovery = coalesce refreshes until the active search ends"]
#[doc = "Late events = join only a worker held by the running state"]
#[doc = "Authorize Initialize by home screen -> Start"]
#[doc = "Authorize Refresh by search controller -> Start"]
#[doc = "Authorize Result by active worker -> Join, Start"]
#[doc = "Authorize Started by worker launcher -> none"]
impl<Job> MultiEffectMachine for State<Job> {
  type State = Self;
  type Request = Request<Job>;
  type Effect = Work<Job>;
  type Input = ();

  fn initialize(
    _: &(),
    _: Option<Self>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    effects.offer(Work::Start(&SEARCHES))?;
    Ok(Self::Starting)
  }

  fn handle(
    state: Self,
    request: Request<Job>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    match state {
      Self::Starting => handle_starting(request),
      Self::Idle => handle_idle(request, effects),
      Self::Running(job) => handle_running(job, request, effects),
      Self::RefreshNeeded(job) => handle_refresh(job, request, effects),
    }
  }
}

fn handle_starting<Job>(request: Request<Job>) -> Result<State<Job>, Never> {
  Ok(match request {
    Request::Started(Some(job)) => State::Running(job),
    Request::Started(None) => State::Idle,
    Request::Refresh | Request::Result(Search::Going | Search::Finished | Search::Failed) => {
      State::Starting
    }
  })
}

fn handle_idle<Job>(
  request: Request<Job>,
  effects: &mut impl EffectCollector<Work<Job>>,
) -> Result<State<Job>, Never> {
  match request {
    Request::Refresh => {
      effects.offer(Work::Start(&[Discovery::Complete]))?;

      Ok(State::Starting)
    }
    Request::Started(_) | Request::Result(Search::Going | Search::Finished | Search::Failed) => {
      Ok(State::Idle)
    }
  }
}

fn handle_running<Job>(
  job: Job,
  request: Request<Job>,
  effects: &mut impl EffectCollector<Work<Job>>,
) -> Result<State<Job>, Never> {
  match request {
    Request::Refresh => Ok(State::RefreshNeeded(job)),
    Request::Result(Search::Finished | Search::Failed) => {
      effects.offer(Work::Join(job))?;

      Ok(State::Idle)
    }
    Request::Started(_) | Request::Result(Search::Going) => Ok(State::Running(job)),
  }
}

fn handle_refresh<Job>(
  job: Job,
  request: Request<Job>,
  effects: &mut impl EffectCollector<Work<Job>>,
) -> Result<State<Job>, Never> {
  match request {
    Request::Refresh => Ok(State::RefreshNeeded(job)),
    Request::Result(Search::Finished | Search::Failed) => {
      effects.offer_all([Work::Join(job), Work::Start(&[Discovery::Complete])])?;

      Ok(State::Starting)
    }
    Request::Started(_) | Request::Result(Search::Going) => Ok(State::RefreshNeeded(job)),
  }
}

impl<Job> State<Job> {
  pub fn current(&self) -> Result<Option<&Job>, Never> {
    Ok(match self {
      Self::Idle | Self::Starting => None,
      Self::Running(job) | Self::RefreshNeeded(job) => Some(job),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repeated_changes_join_once_before_the_replacement() {
    let Ok(first) = State::transition(State::Running(1), Request::Refresh);
    let Ok(again) = State::transition(first.state, Request::Refresh);
    assert!(again.effects.is_empty());
    let Ok(done) = State::transition(again.state, Request::Result(Search::Failed));
    assert_eq!(
      done.effects,
      [Work::Join(1), Work::Start(&[Discovery::Complete])]
    );
    let Ok(failed) = State::transition(done.state, Request::Started(None));
    let Ok(retry) = State::transition(failed.state, Request::Refresh);
    assert_eq!(retry.effects, [Work::Start(&[Discovery::Complete])]);
  }

  #[test]
  fn startup_asks_for_both_scans_and_owns_the_new_job() {
    let Ok(start) = State::initial_transition(&(), None);
    assert_eq!(start.effects, [Work::Start(&SEARCHES)]);
    let Ok(running) = State::transition(start.state, Request::Started(Some(2)));
    assert_eq!(running.state.current(), Ok(Some(&2)));
  }
}
