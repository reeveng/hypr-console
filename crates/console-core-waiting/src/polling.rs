//! An absent probe requests another observation, including one at the deadline.

use console_core_iteration::Endless;
use console_core_schedules::polling::{Observation, Polling, State, Work};
use console_core_schedules::{GapPolicy, Schedule};

use crate::clock::Clock;

pub(super) fn wait<C: Clock, Subject, Value, Failure>(
  clock: &mut C,
  schedule: Schedule,
  handed: &mut Subject,
  look: impl Fn(&mut Subject) -> Result<Option<Value>, Failure>,
) -> Result<Option<Value>, Failure> {
  let Ok(began) = clock.elapsed();
  let ended = crate::drive::<Polling<_>, _, _>(
    &(schedule, began, GapPolicy::UntilDeadline),
    clock,
    handed,
    |timer, subject, effect| match effect {
      Work::Probe => {
        let Ok(observation) = probe(timer, look(subject));
        observation
      }
      Work::Pause(gap) => {
        let Ok(()) = timer.pause(gap);
        let Ok(now) = timer.elapsed();
        Observation::Paused(now)
      }
    },
  );

  match ended {
    Ok(State::Finished(result)) => result,
    Ok(State::Probing(..) | State::Pausing(..)) | Err(Endless) => Ok(None),
  }
}

fn probe<Value, Failure>(
  clock: &mut impl Clock,
  answer: Result<Option<Value>, Failure>,
) -> Result<Observation<Result<Option<Value>, Failure>>, console_core_never::Never> {
  Ok(match answer {
    Ok(None) => {
      let Ok(now) = clock.elapsed();
      Observation::Retry {
        now,
        exhausted: Ok(None),
      }
    }
    Ok(Some(value)) => Observation::Complete(Ok(Some(value))),
    Err(failure) => Observation::Complete(Err(failure)),
  })
}
