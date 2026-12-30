//! Single-threaded deterministic driving for effects whose inputs are controlled by a test.
//! Each command has a fresh poll budget, including all intermediate timer deadlines.

use core::ops::ControlFlow;
use core::task::{Context, Poll};
use std::sync::mpsc::{Receiver, TryRecvError};

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_effect_latch::Readiness;
use console_core_iteration::reject::RejectSome;
use console_core_never::Never;
use console_core_time::{Duration, DurationArithmetic};

use super::{Cancel, Effect, Exit, Runtime, Task, TestClock, scoped};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriveError {
  PollLimit,
}

impl core::fmt::Display for DriveError {
  fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      Self::PollLimit => out.write_str("the test driver exhausted its poll budget"),
    }
  }
}

impl core::error::Error for DriveError {}

enum Root<A, E> {
  Running(Task<A, E>),
  Finished(Exit<A, E>),
}

impl<A, E> Root<A, E> {
  fn poll_ready(
    &mut self,
    requests: &Receiver<()>,
    context: &mut Context<'_>,
  ) -> Result<ControlFlow<()>, Never> {
    let task = match (&mut *self, requests.try_recv()) {
      (Root::Running(task), Ok(())) => task,
      (Root::Finished(_), _)
      | (Root::Running(_), Err(TryRecvError::Empty | TryRecvError::Disconnected)) => {
        return Ok(ControlFlow::Break(()));
      }
    };

    match task.as_mut().poll(context) {
      Poll::Ready(exit) => {
        *self = Self::Finished(exit);
        Ok(ControlFlow::Break(()))
      }
      Poll::Pending => Ok(ControlFlow::Continue(())),
    }
  }
}

#[doc = "A private clock and the same scoped root used by the hosted runtime."]
#[doc = "Interrupt an unfinished root and drive its finalizers before leaving the test."]
#[doc = "External inputs must be delivered by the test. The driver never waits for I/O."]
#[must_use]
pub struct TestDriver<A, E> {
  root: Root<A, E>,
  clock: TestClock,
  ready: Readiness,
  cancel: Cancel,
  budget: u32,
}

impl Runtime {
  #[doc = "Start at virtual time zero with this runtime's recorder and no other roots."]
  pub fn test_driver<A, E, R>(
    &self,
    effect: Effect<A, E, R>,
    services: R,
    budget: u32,
  ) -> Result<TestDriver<A, E>, Never>
  where
    A: Send + 'static,
    E: Send + 'static,
    R: Send + Sync + 'static,
  {
    let clock = TestClock::default();
    let runtime = Runtime(
      console_core_effect_clock::Clock::Test(clock.clone()),
      self.1.clone(),
    );
    let Ok(context) = runtime.context::<E, R>(services);
    let Ok(ready) = Readiness::new(|| {});
    ready.waker.wake_by_ref();
    Ok(TestDriver {
      cancel: context.cancel.clone(),
      root: Root::Running(scoped(effect, context)),
      clock,
      ready,
      budget,
    })
  }
}

impl<A, E> TestDriver<A, E> {
  pub fn elapsed(&self) -> Result<Duration, Never> {
    self.clock.elapsed()
  }

  pub fn exit(&self) -> Result<Option<&Exit<A, E>>, Never> {
    Ok(match &self.root {
      Root::Running(_) => None,
      Root::Finished(exit) => Some(exit),
    })
  }

  pub fn interrupt(&mut self) -> Result<(), DriveError> {
    let Ok(()) = self.cancel.interrupt();
    self.run_until_idle()
  }

  pub fn run_until_idle(&mut self) -> Result<(), DriveError> {
    let mut remaining = self.budget;
    self.settle(&mut remaining)
  }

  fn settle(&mut self, remaining: &mut u32) -> Result<(), DriveError> {
    let mut context = Context::from_waker(&self.ready.waker);

    for _ in 0..*remaining {
      let Ok(progress) = self.root.poll_ready(&self.ready.requests, &mut context);

      match progress {
        ControlFlow::Break(()) => return Ok(()),
        ControlFlow::Continue(()) => *remaining = remaining.within_limits_subtract(1),
      }
    }

    match (&self.root, self.ready.requests.try_recv()) {
      (Root::Running(_), Ok(())) => {
        self.ready.waker.wake_by_ref();
        Err(DriveError::PollLimit)
      }
      (Root::Finished(_), _)
      | (Root::Running(_), Err(TryRecvError::Empty | TryRecvError::Disconnected)) => Ok(()),
    }
  }

  pub fn advance_to_next_deadline(&mut self) -> Result<Option<Duration>, DriveError> {
    let mut remaining = self.budget;
    self.settle(&mut remaining)?;
    let Ok(next) = self.clock.next_deadline();

    match next {
      Some(at) => {
        let Ok(now) = self.elapsed();
        let Ok(()) = self.clock.adjust(at.within_limits_subtract(now));
        self.settle(&mut remaining)?;
      }
      None => {}
    }

    Ok(next)
  }

  pub fn advance_by(&mut self, by: Duration) -> Result<(), DriveError> {
    let Ok(start) = self.elapsed();
    let end = start.within_limits_add(by);
    self.advance_until(end)?;
    let Ok(advanced) = self.elapsed();
    let Ok(()) = self.clock.adjust(end.within_limits_subtract(advanced));
    Ok(())
  }

  fn advance_until(&mut self, end: Duration) -> Result<(), DriveError> {
    let mut remaining = self.budget;
    self.settle(&mut remaining)?;

    let maximum_deadlines = remaining;

    for _ in 0..=maximum_deadlines {
      let Ok(next) = self.clock.next_deadline();
      let at = match next.reject(|at| *at > end) {
        Some(deadline) => deadline,
        None => return Ok(()),
      };
      let Ok(now) = self.elapsed();
      let Ok(()) = self.clock.adjust(at.within_limits_subtract(now));
      self.settle(&mut remaining)?;
    }

    Err(DriveError::PollLimit)
  }

  fn close(&mut self) -> Result<(), DriveError> {
    let Ok(()) = self.cancel.interrupt();
    self.advance_until(Duration::MAX)
  }
}

impl<A, E> Drop for TestDriver<A, E> {
  fn drop(&mut self) {
    match self.root {
      Root::Finished(_) => {}
      Root::Running(_) => {
        let _cleanup = crate::portable::run_on_drop(
          Self::close,
          self,
          "An abandoned test root must interrupt its children and drive virtual cleanup before its clock is dropped.",
        );
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_exhausted_budget_keeps_the_next_poll_ready() -> Result<(), DriveError> {
    let task = Effect::<u8, ()>::from_async(|_| async {
      let Ok(()) = crate::yield_now().await;
      Ok(7)
    });
    let Ok(mut driver) = Runtime::default().test_driver(task, (), 1);
    assert_eq!(driver.run_until_idle(), Err(DriveError::PollLimit));
    driver.run_until_idle()?;
    assert!(matches!(driver.exit(), Ok(Some(Exit::Success(7)))));
    Ok(())
  }

  #[test]
  fn repeated_requests_coalesce_and_a_late_wake_is_harmless() {
    let Ok(ready) = Readiness::new(|| {});
    ready.waker.wake_by_ref();
    ready.waker.wake_by_ref();
    assert_eq!(ready.requests.try_recv(), Ok(()));
    assert_eq!(ready.requests.try_recv(), Err(TryRecvError::Empty));
    drop(ready.requests);
    ready.waker.wake();
  }
}
