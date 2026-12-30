//! A scheduled probe and its interruptible pause share one owner. Only the
//! driver observes time. Each effect must return exactly one synchronous reply.

use crate::{Attempt, GapPolicy, Recovery, RetryDelay, Schedule};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;

pub enum State<Exit> {
  Probing(Attempt, GapPolicy),
  Pausing(RetryDelay, GapPolicy),
  Finished(Exit),
}

pub enum Observation<Exit> {
  Complete(Exit),
  Retry { now: Duration, exhausted: Exit },
  Paused(Duration),
  Interrupted(Exit),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Work {
  Probe,
  Pause(Duration),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Clock])
  }
}

pub struct Polling<Exit>(core::marker::PhantomData<Exit>);

#[doc = "Owner = Caller supplying the schedule and one synchronous interpreter"]
#[doc = "Lifetime = 1 schedule until completion, exhaustion or interruption"]
#[doc = "Cost = 1 probe or pause per turn, with one outstanding reply"]
#[doc = "Failure = A terminal result or interrupted wait ends the run with its original outcome."]
#[doc = "Recovery = A retryable probe waits for the scheduled gap or returns its exhaustion outcome."]
#[doc = "Late events = Finished polls ignore replies. Only a pending pause accepts clock and interruption replies."]
#[doc = "Authorize Initialize by poll caller -> Probe"]
#[doc = "Authorize Complete by probe -> none"]
#[doc = "Authorize Retry by probe -> Pause"]
#[doc = "Authorize Paused by clock -> Probe"]
#[doc = "Authorize Interrupted by pause owner -> none"]
impl<Exit> SingleEffectMachine for Polling<Exit> {
  type Input = (Schedule, Duration, GapPolicy);
  type State = State<Exit>;
  type Request = Observation<Exit>;
  type Effect = Work;

  fn initialize(
    &(schedule, began, policy): &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Work>, Never> {
    let Ok(attempt) = schedule.start(began);
    Ok(SingleTransition {
      state: State::Probing(attempt, policy),
      effect: Some(Work::Probe),
    })
  }

  fn handle(
    state: Self::State,
    observation: Self::Request,
  ) -> Result<SingleTransition<Self::State, Work>, Never> {
    let (next, effect) = match (state, observation) {
      (State::Probing(..), Observation::Complete(exit))
      | (State::Pausing(..), Observation::Interrupted(exit)) => (State::Finished(exit), None),
      (State::Probing(attempt, policy), Observation::Retry { now, exhausted }) => {
        let Ok(recovery) = attempt.retry(now, policy);

        match recovery {
          Recovery::Exhausted => (State::Finished(exhausted), None),
          Recovery::Pause { gap, backoff } => {
            (State::Pausing(backoff, policy), Some(Work::Pause(gap)))
          }
        }
      }
      (State::Pausing(backoff, policy), Observation::Paused(now)) => {
        let Ok(attempt) = backoff.begin_attempt(now);
        (State::Probing(attempt, policy), Some(Work::Probe))
      }
      (unchanged @ State::Probing(..), Observation::Paused(_) | Observation::Interrupted(_))
      | (unchanged @ State::Pausing(..), Observation::Complete(_) | Observation::Retry { .. })
      | (unchanged @ State::Finished(_), _) => (unchanged, None),
    };

    Ok(SingleTransition { state: next, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn interrupted_pause_and_late_clock_cannot_restart_a_probe() {
    let gap = Duration::from_secs(2);
    let Ok(schedule) = Schedule::spaced(gap);
    let Ok(start) =
      Polling::initialize(&(schedule, Duration::ZERO, GapPolicy::FullInterval), None);
    assert_eq!(start.effect, Some(Work::Probe));
    let Ok(waiting) = Polling::handle(
      start.state,
      Observation::Retry {
        now: Duration::ZERO,
        exhausted: "expired",
      },
    );
    assert_eq!(waiting.effect, Some(Work::Pause(gap)));
    let Ok(stale) = Polling::handle(waiting.state, Observation::Complete("stale"));
    assert_eq!(stale.effect, None);
    let Ok(stop) = Polling::handle(stale.state, Observation::Interrupted("cancelled"));
    assert_eq!(stop.effect, None);
    let Ok(late) = Polling::handle(stop.state, Observation::Paused(gap));
    assert!(matches!(late.state, State::Finished("cancelled")));
    assert_eq!(late.effect, None);
  }
}
