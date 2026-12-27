//! Single-threaded deterministic driving for effects whose inputs are controlled by a test.
//! Each command has a fresh poll budget, including all intermediate timer deadlines.

use core::ops::ControlFlow;
use core::sync::atomic::{AtomicBool, Ordering};
use core::task::{Context, Poll, Waker};
use std::sync::Arc;
use std::task::Wake;

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::RejectSome;
use console_core_never::Never;
use console_core_time::{Duration, DurationArithmetic};

use super::{Cancel, Effect, Exit, Runtime, Task, TestClock, scoped};

struct Ready(AtomicBool);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the standard Wake interface shares a single readiness flag with all cloned wakers"
  )
)]
impl Wake for Ready {
  fn wake(self: Arc<Self>) {
    self.wake_by_ref();
  }

  fn wake_by_ref(self: &Arc<Self>) {
    self.0.store(true, Ordering::SeqCst);
  }
}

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
    ready: &Ready,
    context: &mut Context<'_>,
  ) -> Result<ControlFlow<()>, Never> {
    let task = match (&mut *self, ready.0.swap(false, Ordering::SeqCst)) {
      (Root::Running(task), true) => task,
      (Root::Finished(_), _) | (Root::Running(_), false) => return Ok(ControlFlow::Break(())),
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
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the driver owns the root and shares its wake flag and cancellation signal with registered futures"
  )
)]
pub struct TestDriver<A, E> {
  root: Root<A, E>,
  clock: TestClock,
  ready: Arc<Ready>,
  cancel: Arc<Cancel>,
  budget: u32,
}

impl Runtime {
  #[doc = "Start at virtual time zero with this runtime's recorder and no other roots."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the root and its driver must use the same cancellation signal and wake flag"
    )
  )]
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
    let runtime = Runtime(super::clock::Clock::Test(clock.clone()), self.1.clone());
    let Ok(context) = runtime.context::<E, R>(services);
    Ok(TestDriver {
      cancel: Arc::clone(&context.cancel),
      root: Root::Running(scoped(effect, context)),
      clock,
      ready: Arc::new(Ready(AtomicBool::new(true))),
      budget,
    })
  }
}

impl<A, E> TestDriver<A, E> {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the test reads a snapshot of the private driver state"
    )
  )]
  pub fn elapsed(&self) -> Duration {
    self.clock.elapsed()
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the test reads a snapshot of the private driver state"
    )
  )]
  pub fn exit(&self) -> Option<&Exit<A, E>> {
    match &self.root {
      Root::Running(_) => None,
      Root::Finished(exit) => Some(exit),
    }
  }

  pub fn interrupt(&mut self) -> Result<(), DriveError> {
    let Ok(()) = self.cancel.interrupt();
    self.run_until_idle()
  }

  pub fn run_until_idle(&mut self) -> Result<(), DriveError> {
    let mut remaining = self.budget;
    self.settle(&mut remaining)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "a standard waker retains the readiness flag across polls"
    )
  )]
  fn settle(&mut self, remaining: &mut u32) -> Result<(), DriveError> {
    let wake = Waker::from(Arc::clone(&self.ready));
    let mut context = Context::from_waker(&wake);

    for _ in 0..*remaining {
      let Ok(progress) = self.root.poll_ready(&self.ready, &mut context);

      match progress {
        ControlFlow::Break(()) => return Ok(()),
        ControlFlow::Continue(()) => *remaining = remaining.within_limits_subtract(1),
      }
    }

    match (&self.root, self.ready.0.load(Ordering::SeqCst)) {
      (Root::Running(_), true) => Err(DriveError::PollLimit),
      (Root::Finished(_), _) | (Root::Running(_), false) => Ok(()),
    }
  }

  pub fn advance_to_next_deadline(&mut self) -> Result<Option<Duration>, DriveError> {
    let mut remaining = self.budget;
    self.settle(&mut remaining)?;
    let Ok(next) = self.clock.next_deadline();

    match next {
      Some(at) => {
        self.clock.adjust(at.within_limits_subtract(self.elapsed()));
        self.settle(&mut remaining)?;
      }
      None => {}
    }

    Ok(next)
  }

  pub fn advance_by(&mut self, by: Duration) -> Result<(), DriveError> {
    let end = self.elapsed().within_limits_add(by);
    self.advance_until(end)?;
    self
      .clock
      .adjust(end.within_limits_subtract(self.elapsed()));
    Ok(())
  }

  fn advance_until(&mut self, end: Duration) -> Result<(), DriveError> {
    let mut remaining = self.budget;
    self.settle(&mut remaining)?;

    for _ in 0..=remaining {
      let Ok(next) = self.clock.next_deadline();
      let at = match next.reject(|at| *at > end) {
        Some(deadline) => deadline,
        None => return Ok(()),
      };
      self.clock.adjust(at.within_limits_subtract(self.elapsed()));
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
