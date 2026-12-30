//! Drive one root to completion, parking on its timer registry or a reply.

#![forbid(unsafe_code)]

use console_core_effect_latch::Readiness;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_program_lifetime::{Cause, Defect, Exit};
use core::future::{Future, poll_fn};
use core::task::{Context, Poll};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::thread;

pub fn poll_with<'a, S, T>(
  state: &'a mut S,
  mut poll: impl FnMut(&mut S, &mut Context<'_>) -> Poll<T> + 'a,
) -> Result<impl Future<Output = T> + 'a, Never> {
  Ok(poll_fn(move |cx| poll(state, cx)))
}

pub enum DriverWait<'a> {
  Reply,
  Timers(&'a console_core_effect_clock::Clock),
}

#[doc = "The channel owns the wake token. Unparking only prompts a check, so a stale thread token never authorizes another poll."]
fn readiness() -> Result<Readiness, Never> {
  let driver = thread::current();
  Readiness::new(move || driver.unpark())
}

impl DriverWait<'_> {
  fn wait(&self, ready: &Readiness) -> Result<(), Endless> {
    let delay = match self {
      DriverWait::Reply => None,
      DriverWait::Timers(clock) => {
        let Ok(next) = clock.next_delay();
        next
      }
    };

    match delay {
      Some(gap) => match ready.requests.recv_timeout(gap) {
        Ok(()) | Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => Ok(()),
      },
      None => iterate((), |()| {
        Ok(match ready.requests.try_recv() {
          Ok(()) | Err(TryRecvError::Disconnected) => Step::Halt(()),
          Err(TryRecvError::Empty) => {
            thread::park();
            Step::Again(())
          }
        })
      }),
    }
  }
}

#[must_use]
pub fn drive<A, E>(
  work: impl Future<Output = Exit<A, E>>,
  waiting: DriverWait<'_>,
) -> Exit<A, E> {
  let pinned = core::pin::pin!(work);
  let Ok(ready) = readiness();
  let ended = iterate(pinned, |mut task| {
    let mut cx = Context::from_waker(&ready.waker);

    match task.as_mut().poll(&mut cx) {
      Poll::Ready(exit) => Ok(Step::Halt(exit)),
      Poll::Pending => match waiting.wait(&ready) {
        Ok(()) => Ok(Step::Again(task)),
        Err(fault) => Ok(Step::Halt(Exit::Failure(Cause::Die(Defect::Iteration(
          fault,
        ))))),
      },
    }
  });

  match ended {
    Ok(exit) => exit,
    Err(error) => Exit::Failure(Cause::Die(Defect::Iteration(error))),
  }
}

#[derive(Clone, Copy)]
enum Yield {
  Requested,
  Scheduled,
}

pub async fn yield_once() -> Result<(), Never> {
  let mut yielded = Yield::Requested;
  let Ok(wait) = poll_with(&mut yielded, |state, cx| match state {
    Yield::Requested => {
      *state = Yield::Scheduled;
      cx.waker().wake_by_ref();
      Poll::Pending
    }
    Yield::Scheduled => Poll::Ready(()),
  });
  wait.await;

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn wakes_before_parking_coalesce_and_each_wait_consumes_one_token() {
    let Ok(ready) = readiness();
    let clock = console_core_effect_clock::Clock::Test(Default::default());

    for wait in [DriverWait::Reply, DriverWait::Timers(&clock)] {
      ready.waker.wake_by_ref();
      ready.waker.wake_by_ref();
      assert_eq!(wait.wait(&ready), Ok(()));
      assert_eq!(ready.requests.try_recv(), Err(TryRecvError::Empty));
    }
  }
}
