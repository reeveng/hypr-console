use console_core_time::ElapsedTime;
use std::sync::Condvar;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_time::Duration;

use crate::nonpoison::{Mutex, unpoison};

#[doc = "Exclusive access with a deadline for acquiring it."]
#[doc = "The caller controls how long the work runs after acquiring access."]
pub struct TimedMutex<T> {
  value: Mutex<Option<T>>,
  available: Condvar,
}

#[doc = "Returning the value wakes all waiters because each waiter has its own deadline."]
struct Guard<'a, T> {
  lock: &'a TimedMutex<T>,
  value: Option<T>,
}

impl<T> Drop for Guard<'_, T> {
  fn drop(&mut self) {
    #[cfg_attr(
      dylint_lib = "explicit112_blocking_scope",
      expect(
        explicit112_blocking_scope,
        reason = "return the borrowed value even on unwind before waking waiters whose deadlines are still live"
      )
    )]
    let previous = core::mem::replace(&mut *self.lock.value.lock(), self.value.take());
    drop(previous);
    self.lock.available.notify_all();
  }
}

impl<T> TimedMutex<T> {
  pub fn new(value: T) -> Result<Self, Never> {
    Ok(Self {
      value: Mutex::new(Some(value)),
      available: Condvar::new(),
    })
  }

  #[doc = "Return None if the deadline passes before the work can acquire the value."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the timed acquisition interface preserves the optional callback answer used by existing callers"
    )
  )]
  pub fn with_until<R, Time: Copy + ElapsedTime>(
    &self,
    deadline: Time,
    now: impl Fn() -> Time,
    work: impl FnOnce(&mut T) -> R,
  ) -> Option<R> {
    let Ok(acquired) = self.take_until(deadline, now);
    let value = acquired?;
    let mut held = Guard {
      lock: self,
      value: Some(value),
    };
    held.value.as_mut().map(work)
  }

  fn take_until<Time: Copy + ElapsedTime>(
    &self,
    deadline: Time,
    now: impl Fn() -> Time,
  ) -> Result<Option<T>, Never> {
    let initial_slot = self.value.lock();

    let outcome = iterate(initial_slot, |mut slot| {
      let remaining = deadline.time_since_or_zero(now());

      match remaining {
        Duration::ZERO => return Ok(Step::Halt(None)),
        _remaining => {}
      }

      match slot.take() {
        Some(value) => Ok(Step::Halt(Some(value))),
        None => {
          let (returned_slot, timeout) = unpoison(self.available.wait_timeout(slot, remaining));
          Ok(match WaitStatus::from(timeout.timed_out()) {
            WaitStatus::TimedOut => Step::Halt(None),
            WaitStatus::Notified => Step::Again(returned_slot),
          })
        }
      }
    });

    Ok(match outcome {
      Ok(acquired) => acquired,
      Err(Endless) => None,
    })
  }
}

enum WaitStatus {
  TimedOut,
  Notified,
}

impl ::core::convert::From<bool> for WaitStatus {
  fn from(timed_out: bool) -> Self {
    match timed_out {
      true => Self::TimedOut,
      false => Self::Notified,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_supplied_deadline_refuses_expired_work_without_taking_the_value() {
    let Ok(lock) = TimedMutex::new(1);
    let deadline = Duration::from_secs(2);
    assert_eq!(lock.with_until(deadline, || deadline, |value| *value = 2), None);
    assert_eq!(
      lock.with_until(deadline, || Duration::from_secs(1), |value| *value),
      Some(1)
    );
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit004_no_panic",
    expect(
      explicit004_no_panic,
      reason = "the caught panic exercises the guard release path during unwinding"
    )
  )]
  fn a_panicking_borrower_returns_the_value_for_the_next_waiter() {
    let Ok(lock) = TimedMutex::new(1);
    let value = lock.value.lock().take();
    let failed = std::panic::catch_unwind(|| {
      let _held = Guard { lock: &lock, value };
      panic!("borrow interrupted");
    });
    assert!(matches!(failed, Err(_panic_payload)));
    assert_eq!(*lock.value.lock(), Some(1));
  }
}
