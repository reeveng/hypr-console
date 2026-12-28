//! Run one deferred effect at a time until a step halts or fails.

use console_core_iteration::{Endless, iterate};

use crate::portable::Effect;
pub use console_core_iteration::Step;

#[must_use = "this effect does nothing until it is run"]
pub fn iterate_effect<State, Exit, Failure, Dependency: ?Sized, Next>(
  state: State,
  next: impl Fn(State) -> Next,
) -> impl Effect<Exit, Failure, Dependency>
where
  Failure: From<Endless>,
  Next: Effect<Step<State, Exit>, Failure, Dependency>,
{
  move |services: &mut Dependency| {
    let finished = iterate((state, services), |(current, dependency)| {
      Ok(match next(current).run(dependency) {
        Ok(Step::Again(advanced)) => Step::Again((advanced, dependency)),
        Ok(Step::Halt(exit)) => Step::Halt(Ok(exit)),
        Err(fault) => Step::Halt(Err(fault)),
      })
    });

    match finished {
      Ok(result) => result,
      Err(exhausted) => Err(Failure::from(exhausted)),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[derive(Debug, PartialEq, Eq)]
  enum IterationError {
    Rejected,
    Endless,
  }

  impl From<Endless> for IterationError {
    fn from(_: Endless) -> Self {
      Self::Endless
    }
  }

  #[test]
  fn effects_use_one_supplied_service_and_stop_at_the_halt() {
    let count = iterate_effect(2_u32, |left| {
      move |turns: &mut u32| -> Result<Step<u32, u32>, IterationError> {
        *turns = turns.within_limits_add(1);
        Ok(match left.checked_sub(1) {
          Some(remaining) => Step::Again(remaining),
          None => Step::Halt(*turns),
        })
      }
    });
    let mut turns = 0;

    assert_eq!(count.run(&mut turns), Ok(3));
    assert_eq!(turns, 3);
  }

  #[test]
  fn the_first_failed_effect_stops_iteration() {
    let count = iterate_effect((), |()| {
      |turns: &mut u32| -> Result<Step<(), ()>, IterationError> {
        *turns = turns.within_limits_add(1);
        Err(IterationError::Rejected)
      }
    });
    let mut turns = 0;

    assert_eq!(count.run(&mut turns), Err(IterationError::Rejected));
    assert_eq!(turns, 1);
  }
}
