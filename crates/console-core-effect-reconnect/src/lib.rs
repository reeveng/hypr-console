//! Run interruptible retries on the caller's worker. The polling machine owns
//! the schedule. The driver invokes a single attempt or pause per transition.
//! A caller with its own event loop can use [`schedule`] independently.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use console_core_effect_iteration::{Step, iterate_effect};
use console_core_iteration::Endless;
use console_core_never::Never;
use console_core_schedules::polling::{Observation, Polling, State, Work};
use console_core_schedules::{GapPolicy, Schedule};
use console_core_state_machine::SingleEffectMachine;
use console_core_state_machine::portable::Effect;
use console_core_time::Duration;
use core::ops::ControlFlow;

pub const FIRST: Duration = Duration::from_secs(1);

pub const LONGEST: Duration = Duration::from_secs(60);

pub const STOOD: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
  Another,
  Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
  Elapsed,
  Interrupted,
}

pub fn schedule() -> Result<Schedule, Never> {
  let Ok(growing) = Schedule::exponential(FIRST, LONGEST);

  growing.reset_after(STOOD)
}

#[derive(Debug, PartialEq, Eq)]
pub enum RetryError<E> {
  Failed(E),
  Iteration(Endless),
}

impl<E> From<Endless> for RetryError<E> {
  fn from(error: Endless) -> Self {
    Self::Iteration(error)
  }
}

#[doc = "Retry indefinitely until the attempt or interruptible wait returns a terminal value."]
#[must_use = "this effect does nothing until it is run"]
#[doc = "The reconnect policy has no time limit. Exhaustion without a terminal value indicates driver failure."]
pub fn reconnect<Context, A>(
  once: impl Fn(&mut Context) -> ControlFlow<A>,
  elapsed: impl Fn() -> Result<Duration, Never>,
  wait: impl Fn(&mut Context, Duration) -> ControlFlow<A>,
) -> impl Effect<A, Endless, Context> {
  let Ok(policy) = schedule();
  retry_scheduled(
    policy,
    move |input| once(input).map_break(Ok),
    elapsed,
    move |input, gap| wait(input, gap).map_break(Ok),
  )
  .map_error(|error| match error {
    RetryError::Iteration(fault) => fault,
    RetryError::Failed(()) => Endless,
  })
}

#[doc = "Run immediately and keep the latest retryable failure if the schedule expires."]
#[doc = "Break terminates either step. Continue on an attempt requests another scheduled try."]
#[must_use = "this effect does nothing until it is run"]
pub fn retry_scheduled<Context, A, E>(
  schedule: Schedule,
  once: impl Fn(&mut Context) -> ControlFlow<Result<A, E>, E>,
  elapsed: impl Fn() -> Result<Duration, Never>,
  wait: impl Fn(&mut Context, Duration) -> ControlFlow<Result<A, E>>,
) -> impl Effect<A, RetryError<E>, Context> {
  move |context: &mut Context| {
    let Ok(began) = elapsed();
    let Ok(initial) =
      Polling::<Result<A, E>>::initialize(&(schedule, began, GapPolicy::FullInterval), None);
    let interpret = |input: &mut Context, work| match work {
      Work::Probe => attempted(once(input), &elapsed),
      Work::Pause(gap) => paused(wait(input, gap), &elapsed),
    };

    let perform = &interpret;
    iterate_effect(initial, |turn| {
      move |provider: &mut Context| match (turn.state, turn.effect) {
        (State::Finished(exit), None | Some(_)) => {
          exit.map(Step::Halt).map_err(RetryError::Failed)
        }
        (state @ (State::Probing(..) | State::Pausing(..)), Some(work)) => {
          let Ok(reply) = perform(provider, work);
          let Ok(next) = Polling::handle(state, reply);
          Ok(Step::Again(next))
        }
        (State::Probing(..) | State::Pausing(..), None) => Err(RetryError::Iteration(Endless)),
      }
    })
    .run(context)
  }
}

fn attempted<A, E>(
  result: ControlFlow<Result<A, E>, E>,
  elapsed: &impl Fn() -> Result<Duration, Never>,
) -> Result<Observation<Result<A, E>>, Never> {
  Ok(match result {
    ControlFlow::Break(exit) => Observation::Complete(exit),
    ControlFlow::Continue(failure) => {
      let Ok(now) = elapsed();
      Observation::Retry {
        now,
        exhausted: Err(failure),
      }
    }
  })
}

fn paused<A, E>(
  result: ControlFlow<Result<A, E>>,
  elapsed: &impl Fn() -> Result<Duration, Never>,
) -> Result<Observation<Result<A, E>>, Never> {
  Ok(match result {
    ControlFlow::Break(exit) => Observation::Interrupted(exit),
    ControlFlow::Continue(()) => {
      let Ok(now) = elapsed();
      Observation::Paused(now)
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_time::DurationArithmetic;

  use console_core_schedules::{Decision, Elapsed};

  const FELL_OVER: Elapsed = Elapsed {
    total: Duration::ZERO,
    this_try: Duration::ZERO,
  };

  #[test]
  fn schedule_exhaustion_retains_the_last_failure() {
    let Ok(schedule) = Schedule::asking_every(FIRST, FIRST);
    let elapsed = std::cell::Cell::new(Duration::ZERO);
    let mut attempts = 0_u16;
    let ended = retry_scheduled(
      schedule,
      |count: &mut u16| {
        *count = count.within_limits_add(1);

        ControlFlow::<Result<(), u16>, u16>::Continue(*count)
      },
      || Ok(elapsed.get()),
      |_, gap| {
        elapsed.set(elapsed.get().within_limits_add(gap));

        ControlFlow::Continue(())
      },
    )
    .run(&mut attempts);

    assert_eq!(ended, Err(RetryError::Failed(2)));
    assert_eq!(elapsed.get(), FIRST);
  }

  #[test]
  fn an_interrupted_backoff_does_not_start_another_round() {
    let clock = std::cell::Cell::new(Duration::ZERO);
    let mut history = (Vec::new(), Vec::new());
    let ended = reconnect(
      |(rounds, _): &mut (Vec<Duration>, Vec<Duration>)| {
        rounds.push(clock.get());

        ControlFlow::Continue(())
      },
      || Ok(clock.get()),
      |(_, gaps), gap| {
        gaps.push(gap);
        clock.set(clock.get().within_limits_add(gap));

        match gaps.as_slice() {
          [_first] => ControlFlow::Continue(()),
          [] | [_, _, ..] => ControlFlow::Break(()),
        }
      },
    )
    .run(&mut history);

    let (rounds, gaps) = history;
    assert_eq!(ended, Ok(()));
    assert_eq!(rounds, [Duration::ZERO, FIRST]);
    assert_eq!(gaps, [FIRST, FIRST.within_limits_multiply(2)]);
  }

  #[test]
  fn the_first_wait_is_short_enough_to_be_a_blink() {
    let Ok(schedule) = schedule();
    let Ok(mut driver) = schedule.driver();
    let Ok(first) = driver.next(FELL_OVER);

    assert!(FIRST <= Duration::from_secs(1));
    assert_eq!(first, Decision::Continue(FIRST));
  }

  #[test]
  fn a_far_end_that_never_answers_is_left_alone_for_longer_and_never_longer_than_the_longest() {
    let Ok(schedule) = schedule();
    let Ok(mut driver) = schedule.driver();
    let mut waits: Vec<Decision> = Vec::new();

    for _ in 0..10 {
      let Ok(decided) = driver.next(FELL_OVER);

      waits.push(decided);
    }

    assert_eq!(waits.last(), Some(&Decision::Continue(LONGEST)));

    for wait in waits {
      assert_ne!(
        wait,
        Decision::Finished,
        "a subscription is made again forever"
      );
    }
  }

  #[test]
  fn a_subscription_that_stood_starts_the_waiting_over() {
    let Ok(schedule) = schedule();
    let Ok(mut driver) = schedule.driver();

    for _ in 0..5 {
      let Ok(_growing) = driver.next(FELL_OVER);
    }

    let Ok(after_it_stood) = driver.next(Elapsed {
      total: Duration::ZERO,
      this_try: STOOD,
    });

    assert_eq!(after_it_stood, Decision::Continue(FIRST));
  }

  #[test]
  fn a_try_that_failed_at_once_keeps_the_wait_growing() {
    let Ok(schedule) = schedule();
    let Ok(mut driver) = schedule.driver();
    let Ok(_first) = driver.next(FELL_OVER);
    let Ok(nearly) = driver.next(Elapsed {
      total: Duration::ZERO,
      this_try: Duration::from_millis(4_999),
    });

    assert_eq!(nearly, Decision::Continue(FIRST.within_limits_multiply(2)));
  }

  #[test]
  fn construction_and_drop_do_not_read_time_or_start_work() {
    let observations = core::cell::Cell::new(Vec::new());
    let pending = reconnect(
      |_: &mut ()| ControlFlow::Break(()),
      || {
        observations.set(vec![FIRST]);
        Ok(Duration::ZERO)
      },
      |_, _| ControlFlow::Continue(()),
    );
    drop(pending);
    assert!(observations.take().is_empty());
  }
}
