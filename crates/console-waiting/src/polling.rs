//! Scheduled probes receive their replies and clock observations as requests.

use core::marker::PhantomData;

use console_core_iteration::{Endless, Step, iterate};
use console_core_schedules::{Attempt, RetryDelay, GapPolicy, Recovery, Schedule};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;

use crate::clock::Clock;

enum State<Value, Failure> {
  Probing(Attempt),
  Pausing(RetryDelay),
  Finished(Result<Option<Value>, Failure>),
}

enum Observation<Value, Failure> {
  Found(Value),
  Failed(Failure),
  Absent(Duration),
  Paused(Duration),
}

enum PollEffect {
  Probe,
  Pause(Duration),
}

impl EffectDependencies for PollEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Clock])
  }
}

struct Polling<Value, Failure>(PhantomData<(Value, Failure)>);

impl<Value, Failure> SingleEffectMachine for Polling<Value, Failure> {
  type Input = (Schedule, Duration);
  type State = State<Value, Failure>;
  type Request = Observation<Value, Failure>;
  type Effect = PollEffect;

  fn initialize(
    &(schedule, began): &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, PollEffect>, Never> {
    let Ok(attempt) = schedule.start(began);
    Ok(SingleTransition {
      state: State::Probing(attempt),
      effect: Some(PollEffect::Probe),
    })
  }

  fn handle(
    state: Self::State,
    observation: Self::Request,
  ) -> Result<SingleTransition<Self::State, PollEffect>, Never> {
    let (next, effect) = match (state, observation) {
      (State::Probing(_), Observation::Found(value)) => (State::Finished(Ok(Some(value))), None),
      (State::Probing(_), Observation::Failed(error)) => (State::Finished(Err(error)), None),
      (State::Probing(attempt), Observation::Absent(now)) => {
        let Ok(recovery) = attempt.retry(now, GapPolicy::UntilDeadline);

        match recovery {
          Recovery::Exhausted => (State::Finished(Ok(None)), None),
          Recovery::Pause { gap, backoff } => {
            (State::Pausing(backoff), Some(PollEffect::Pause(gap)))
          }
        }
      }
      (State::Pausing(backoff), Observation::Paused(now)) => {
        let Ok(attempt) = backoff.begin_attempt(now);
        (State::Probing(attempt), Some(PollEffect::Probe))
      }
      (unchanged @ State::Probing(_), Observation::Paused(_))
      | (
        unchanged @ State::Pausing(_),
        Observation::Found(_) | Observation::Failed(_) | Observation::Absent(_),
      )
      | (unchanged @ State::Finished(_), _) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

pub(super) fn wait<C: Clock, Subject, Value, Failure>(
  clock: &mut C,
  schedule: Schedule,
  handed: &mut Subject,
  look: impl Fn(&mut Subject) -> Result<Option<Value>, Failure>,
) -> Result<Option<Value>, Failure> {
  let Ok(began) = clock.elapsed();
  let Ok(started) = Polling::initialize(&(schedule, began), None);
  let ended = iterate((started, clock, handed), |(turn, timer, subject)| {
    let observation = match turn.effect {
      Some(PollEffect::Probe) => match look(subject) {
        Ok(Some(value)) => Observation::Found(value),
        Err(error) => Observation::Failed(error),
        Ok(None) => {
          let Ok(now) = timer.elapsed();
          Observation::Absent(now)
        }
      },
      Some(PollEffect::Pause(gap)) => {
        let Ok(()) = timer.pause(gap);
        let Ok(now) = timer.elapsed();
        Observation::Paused(now)
      }
      None => return Ok(Step::Halt(turn.state)),
    };
    let Ok(next) = Polling::handle(turn.state, observation);

    Ok(Step::Again((next, timer, subject)))
  });

  match ended {
    Ok(State::Finished(result)) => result,
    Ok(State::Probing(_) | State::Pausing(_)) | Err(Endless) => Ok(None),
  }
}
