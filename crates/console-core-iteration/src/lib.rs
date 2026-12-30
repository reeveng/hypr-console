//! A state stepped again and again until a step says it is done.
//!
//! EXPLICIT053 and EXPLICIT054 took `while` and `loop`, and most of what they
//! found was a list or a sequence of steps, which an iterator already says the
//! end of. What was left was the program that runs for as long as something
//! hands it events -- a daemon waiting on a descriptor, a panel's queue --
//! and those had each written a `loop` whose end was a `return` somewhere in
//! its body. This is that shape written once: the state goes in, a step hands
//! back `Again` with the next state or `Halt` with what the program ends on,
//! and the end is the one variant that says so.
//!
//! The caller owns the lifetime: a deadline or remaining step count belongs
//! in its state, and the step returns `Halt` when that limit is reached. An
//! event loop may instead run until its source closes or shutdown is requested.
//! `iterate` imposes no step count of its own; a step that always returns
//! `Again` keeps running.
//!
//! The state is handed to the step and handed back rather than captured,
//! which is EXPLICIT047's argument: a closure that holds what it writes is a
//! closure whose writes nobody can see at the call.
//!
//! Underneath it is `try_fold` over `repeat`, which has no end of its own. So
//! the one answer it cannot give -- the repetition ending without a step
//! saying `Halt` -- is still an answer here, `Endless`, rather than a value
//! somebody made up for it.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

mod constant;
pub mod reject;

pub use reject::{Reject, RejectSome};

use console_core_never::Never;
use core::fmt;
use core::future::Future;
use core::ops::ControlFlow;
use core::pin::{Pin, pin};
use core::task::{Context, Poll};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Emptiness {
  Empty,
  NonEmpty,
}

impl Emptiness {
  pub fn of_slice<T>(items: &[T]) -> Result<Self, Never> {
    Ok(match items {
      [] => Self::Empty,
      [_, ..] => Self::NonEmpty,
    })
  }

  pub fn of_count(count: u64) -> Result<Self, Never> {
    Ok(match count {
      0 => Self::Empty,
      1.. => Self::NonEmpty,
    })
  }
}

impl From<bool> for Emptiness {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::NonEmpty,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<State, Exit> {
  Again(State),
  Halt(Exit),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endless;

impl fmt::Display for Endless {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      to,
      "the steps ran out without one of them saying it was done"
    )
  }
}

impl core::error::Error for Endless {}

pub fn iterate<State, Exit>(
  state: State,
  step: impl Fn(State) -> Result<Step<State, Exit>, Never>,
) -> Result<Exit, Endless> {
  iterate_retaining(state, step).map_err(|_unfinished| Endless)
}

#[doc = "Return the last state if the step source ends before Halt. Use this when the caller must recover a resource such as a lock guard on every exit."]
#[cfg_attr(
  dylint_lib = "explicit055_no_unbounded_loop",
  expect(
    explicit055_no_unbounded_loop,
    reason = "the caller carries any deadline or step budget in State and decides when to halt"
  )
)]
pub fn iterate_retaining<State, Exit>(
  state: State,
  step: impl Fn(State) -> Result<Step<State, Exit>, Never>,
) -> Result<Exit, State> {
  let flow = core::iter::repeat(()).try_fold(state, |current, ()| {
    let Ok(stepped) = step(current);

    match stepped {
      Step::Again(next) => ControlFlow::Continue(next),
      Step::Halt(exit) => ControlFlow::Break(exit),
    }
  });

  match flow {
    ControlFlow::Break(exit) => Ok(exit),
    ControlFlow::Continue(unfinished) => Err(unfinished),
  }
}

#[doc = "Advance one asynchronous step per poll. A step ends the iteration with Halt or a failure, and dropping the future stops it."]
pub async fn iterate_async<State, Exit, Failure, Next>(
  state: State,
  step: impl Fn(State) -> Next,
) -> Result<Exit, Failure>
where
  Next: Future<Output = Result<Step<State, Exit>, Failure>>,
{
  let pending = pin!(step(state));

  AsyncIteration {
    pending,
    step: &step,
  }
  .await
}

struct AsyncIteration<'step, Next, Advance> {
  pending: Pin<&'step mut Next>,
  step: &'step Advance,
}

impl<State, Exit, Failure, Next, Advance> Future for AsyncIteration<'_, Next, Advance>
where
  Next: Future<Output = Result<Step<State, Exit>, Failure>>,
  Advance: Fn(State) -> Next,
{
  type Output = Result<Exit, Failure>;

  fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
    let iteration = self.get_mut();

    match iteration.pending.as_mut().poll(context) {
      Poll::Pending => Poll::Pending,
      Poll::Ready(Err(fault)) => Poll::Ready(Err(fault)),
      Poll::Ready(Ok(Step::Halt(exit))) => Poll::Ready(Ok(exit)),
      Poll::Ready(Ok(Step::Again(next))) => {
        iteration.pending.set((iteration.step)(next));
        context.waker().wake_by_ref();

        Poll::Pending
      }
    }
  }
}

#[cfg(test)]
mod tests {
  #[test]
  fn counts_and_slices_agree_on_empty_collections() {
    use super::Emptiness;

    assert_eq!(Emptiness::of_slice::<u8>(&[]), Emptiness::of_count(0));
    assert_eq!(Emptiness::of_slice(&[42]), Emptiness::of_count(1));
    assert_eq!(Emptiness::of_count(u64::MAX), Ok(Emptiness::NonEmpty));
  }

  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
  use std::{vec, vec::Vec};

  #[test]
  fn it_steps_until_a_step_says_done_and_ends_on_what_that_step_said() {
    let ended = iterate((3_u8, Vec::new()), |(at, mut seen)| {
      seen.push(at);

      Ok(match at.checked_sub(1) {
        Some(next) => Step::Again((next, seen)),
        None => Step::Halt(seen),
      })
    });

    assert_eq!(ended, Ok(vec![3, 2, 1, 0]));
  }

  #[test]
  fn a_first_step_that_is_done_is_the_only_step() {
    let ended = iterate(0_u32, |steps| {
      Ok(Step::<u32, u32>::Halt(steps.within_limits_add(1)))
    });

    assert_eq!(ended, Ok(1));
  }

  #[test]
  fn an_asynchronous_step_yields_before_starting_the_next() {
    use core::future::ready;
    use core::task::Waker;

    let mut work = pin!(iterate_async(2u32, |remaining| {
      ready(Ok::<_, Never>(match remaining {
        0 => Step::Halt("done"),
        1.. => Step::Again(remaining.within_limits_subtract(1)),
      }))
    }));
    let mut context = Context::from_waker(Waker::noop());

    assert_eq!(work.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(work.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(work.as_mut().poll(&mut context), Poll::Ready(Ok("done")));
  }
}
