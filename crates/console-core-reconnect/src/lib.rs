//! A subscription made again, for as long as someone still wants one.
//!
//! Every watcher on this desktop is a subscription to something else: the
//! compositor's socket, a `pactl subscribe`, a `nmcli monitor`. Each of them
//! was made once, when the program started, and each of them ended the moment
//! the far end went away. What that looks like is not a program that stopped:
//! it is an icon that is still drawn, still right about what it said last, and
//! never right again. A bar full of those reads as a bar that works until you
//! watch it.
//!
//! So a subscription is made again for as long as the program wants one. This
//! is the trying and the waiting between the tries, and nothing else: what is
//! being reached for is the caller's business, and four of them reach for four
//! different things. It is one crate rather than a loop written out in each,
//! because how long a handheld waits before it wakes to ask again is one
//! decision, and four copies of it is four answers waiting to disagree.
//!
//! A driver can run [`retry`] with its own clock and interruptible wait, or
//! use [`schedule`] to decide when its event loop should try again.
//!
//! The decision itself is a `console_core_schedules::Schedule`: a second,
//! twice as long after every try that falls straight over, never longer than a
//! minute, and a second again once a try has stood. It used to be written out
//! here as two functions and a struct that said it twice; it is now said once,
//! in the words every other wait in the tree is said in.

#![cfg_attr(not(any(feature = "host", test)), no_std)]

use console_core_never::Never;
use console_core_schedules::{GapPolicy, Recovery, Schedule};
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

#[doc = "Run on the caller's worker with its monotonic clock and interruptible wait."]
pub fn retry(
  once: impl FnMut() -> Round,
  elapsed: impl FnMut() -> Result<Duration, Never>,
  wait: impl FnMut(Duration) -> Wait,
) -> Result<(), Never> {
  let mut callbacks = (once, wait);
  let Ok(_ended) = retry_with(
    &mut callbacks,
    |(attempt, _)| match attempt() {
      Round::Another => ControlFlow::Continue(()),
      Round::Finished => ControlFlow::Break(()),
    },
    elapsed,
    |(_, pause), delay| match pause(delay) {
      Wait::Elapsed => ControlFlow::Continue(()),
      Wait::Interrupted => ControlFlow::Break(()),
    },
  );

  Ok(())
}

#[doc = "Retry until an attempt or wait supplies a terminal value. None means the schedule finished."]
pub fn retry_with<Context, A>(
  context: &mut Context,
  mut once: impl FnMut(&mut Context) -> ControlFlow<A>,
  elapsed: impl FnMut() -> Result<Duration, Never>,
  mut wait: impl FnMut(&mut Context, Duration) -> ControlFlow<A>,
) -> Result<Option<A>, Never> {
  let Ok(schedule) = schedule();
  let ended = retry_scheduled(
    schedule,
    &mut (context, &mut once, &mut wait),
    |(input, attempt, _)| match attempt(input) {
      ControlFlow::Continue(()) => ControlFlow::Continue(()),
      ControlFlow::Break(done) => ControlFlow::Break(Ok(done)),
    },
    elapsed,
    |(input, _, pause), gap| match pause(input, gap) {
      ControlFlow::Continue(()) => ControlFlow::Continue(()),
      ControlFlow::Break(done) => ControlFlow::Break(Ok(done)),
    },
  );

  Ok(match ended {
    Ok(done) => Some(done),
    Err(()) => None,
  })
}

#[doc = "Run a retry schedule, returning the latest retryable failure when the schedule ends."]
pub fn retry_scheduled<Context, A, E>(
  schedule: Schedule,
  context: &mut Context,
  mut once: impl FnMut(&mut Context) -> ControlFlow<Result<A, E>, E>,
  mut elapsed: impl FnMut() -> Result<Duration, Never>,
  mut wait: impl FnMut(&mut Context, Duration) -> ControlFlow<Result<A, E>>,
) -> Result<A, E> {
  let Ok(started) = elapsed();
  let Ok(mut attempt) = schedule.start(started);

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "each attempt can finish, each retry uses a scheduled gap, and the wait can be interrupted"
    )
  )]
  loop {
    let failure = match once(context) {
      ControlFlow::Continue(failure) => failure,
      ControlFlow::Break(exit) => return exit,
    };

    let Ok(ended) = elapsed();
    let Ok(recovery) = attempt.retry(ended, GapPolicy::FullInterval);
    let (gap, backoff) = match recovery {
      Recovery::Pause { gap, backoff } => (gap, backoff),
      Recovery::Exhausted => return Err(failure),
    };

    match wait(context, gap) {
      ControlFlow::Continue(()) => {}
      ControlFlow::Break(exit) => return exit,
    }

    let Ok(after_the_gap) = elapsed();
    let Ok(next) = backoff.begin_attempt(after_the_gap);
    attempt = next;
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_time::DurationArithmetic;
  use super::*;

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
      &mut attempts,
      |count| {
        *count = count.within_limits_add(1);

        ControlFlow::<Result<(), u16>, u16>::Continue(*count)
      },
      || Ok(elapsed.get()),
      |_, gap| {
        elapsed.set(elapsed.get().within_limits_add(gap));

        ControlFlow::Continue(())
      },
    );

    assert_eq!(ended, Err(2));
    assert_eq!(elapsed.get(), FIRST);
  }

  #[test]
  fn an_interrupted_backoff_does_not_start_another_round() {
    let clock = std::cell::Cell::new(Duration::ZERO);
    let mut history = (Vec::new(), Vec::new());
    let Ok(ended) = retry_with(
      &mut history,
      |(rounds, _)| {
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
    );

    let (rounds, gaps) = history;
    assert_eq!(ended, Some(()));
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
    assert!(
      waits.iter().all(|wait| *wait != Decision::Finished),
      "a subscription is made again forever"
    );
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
  fn retry_stops_when_the_owner_interrupts_backoff() {
    let attempts = core::cell::Cell::new(0_u8);
    let Ok(()) = retry(
      || {
        attempts.set(attempts.get().within_limits_add(1));
        Round::Another
      },
      || Ok(Duration::ZERO),
      |gap| {
        assert_eq!(gap, FIRST);
        Wait::Interrupted
      },
    );

    assert_eq!(attempts.get(), 1);
  }
}
