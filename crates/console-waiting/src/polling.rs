//! Scheduled probes receive their replies and clock observations as requests.

use core::marker::PhantomData;

use console_core_iteration::{Endless, Step, iterate};
use console_core_schedules::{Decision, Driver, Elapsed, Lasting, Schedule};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;

use crate::clock::Clock;

struct Pending {
  began: Duration,
  lasting: Lasting,
  schedule: Driver,
}

enum State<Value, Failure> {
  Probing { pending: Pending, started: Duration },
  Pausing(Pending),
  Finished(Result<Option<Value>, Failure>),
}

enum Observation<Value, Failure> {
  Found(Value),
  Failed(Failure),
  Missing(Duration),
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
    let Ok(driver) = schedule.driver();
    let pending = Pending {
      began,
      lasting: schedule.lasting,
      schedule: driver,
    };

    Ok(SingleTransition {
      state: State::Probing {
        pending,
        started: began,
      },
      effect: Some(PollEffect::Probe),
    })
  }

  fn handle(
    state: Self::State,
    observation: Self::Request,
  ) -> Result<SingleTransition<Self::State, PollEffect>, Never> {
    let (next, effect) = match (state, observation) {
      (State::Probing { .. }, Observation::Found(value)) => {
        (State::Finished(Ok(Some(value))), None)
      }
      (State::Probing { .. }, Observation::Failed(error)) => (State::Finished(Err(error)), None),
      (
        State::Probing {
          mut pending,
          started,
        },
        Observation::Missing(now),
      ) => {
        let total = now.saturating_sub(pending.began);
        let Ok(decision) = pending.schedule.next(Elapsed {
          total,
          this_try: now.saturating_sub(started),
        });

        match decision {
          Decision::Finished => (State::Finished(Ok(None)), None),
          Decision::Continue(gap) => {
            let bounded = match pending.lasting {
              Lasting::Forever => gap,
              Lasting::UpTo(until) => gap.min(until.saturating_sub(total)),
            };

            (State::Pausing(pending), Some(PollEffect::Pause(bounded)))
          }
        }
      }
      (State::Pausing(pending), Observation::Paused(started)) => {
        (State::Probing { pending, started }, Some(PollEffect::Probe))
      }
      (unchanged @ State::Probing { .. }, Observation::Paused(_))
      | (
        unchanged @ State::Pausing(_),
        Observation::Found(_) | Observation::Failed(_) | Observation::Missing(_),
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
          Observation::Missing(now)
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
    Ok(State::Probing { .. } | State::Pausing(_)) | Err(Endless) => Ok(None),
  }
}
