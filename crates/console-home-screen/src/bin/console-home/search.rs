//! A job owns its receiver. Join it before starting another so replies cannot cross between searches.

use super::{Discovery, SEARCHES, Search};
use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};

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

impl<Job> Machine for State<Job> {
  type State = Self;
  type Request = Request<Job>;
  type Effect = Work<Job>;
  type Input = ();

  fn initialize(_: &(), _: Option<Self>, effects: &mut Queue<Work<Job>>) -> Result<Self, Never> {
    effects.offer(Work::Start(&SEARCHES))?;
    Ok(Self::Starting)
  }

  fn handle(
    state: Self,
    request: Request<Job>,
    effects: &mut Queue<Work<Job>>,
  ) -> Result<Self, Never> {
    Ok(match (state, request) {
      (Self::Starting, Request::Started(Some(job))) => Self::Running(job),
      (Self::Starting, Request::Started(None)) => Self::Idle,
      (Self::Idle, Request::Refresh) => {
        effects.offer(Work::Start(&[Discovery::Complete]))?;
        Self::Starting
      }
      (Self::Running(job) | Self::RefreshNeeded(job), Request::Refresh) => {
        Self::RefreshNeeded(job)
      }
      (Self::Running(job), Request::Result(Search::Finished | Search::Failed)) => {
        effects.offer(Work::Join(job))?;
        Self::Idle
      }
      (Self::RefreshNeeded(job), Request::Result(Search::Finished | Search::Failed)) => {
        effects.offer_all([Work::Join(job), Work::Start(&[Discovery::Complete])])?;
        Self::Starting
      }
      (current, _) => current,
    })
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
