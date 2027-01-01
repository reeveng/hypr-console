//! Locks that remain usable after a panic. Callers are responsible for
//! deciding whether protected data can be reused after an interrupted update.

use console_core_iteration::{Step, iterate_retaining};
use std::sync::{self, Condvar, LockResult, PoisonError, TryLockError, TryLockResult};

pub use std::sync::{MutexGuard, RwLockReadGuard, RwLockWriteGuard};

#[must_use]
pub fn unpoison<T>(result: LockResult<T>) -> T {
  match result {
    Ok(value) => value,
    Err(poisoned) => PoisonError::into_inner(poisoned),
  }
}

#[must_use]
pub fn try_guard<T>(result: TryLockResult<T>) -> Option<T> {
  match result {
    Ok(guard) => Some(guard),
    Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
    Err(TryLockError::WouldBlock) => None,
  }
}

enum WaitCondition {
  Pending,
  Ready,
}

impl From<bool> for WaitCondition {
  fn from(waiting: bool) -> Self {
    match waiting {
      true => Self::Pending,
      false => Self::Ready,
    }
  }
}

#[doc = "Recheck the predicate after each wake, including when the mutex is poisoned."]
pub fn wait_while<'a, T>(
  cond: &Condvar,
  guard: MutexGuard<'a, T>,
  waiting: impl FnMut(&mut T) -> bool,
) -> MutexGuard<'a, T> {
  let outcome = iterate_retaining((guard, waiting), |(mut current, mut predicate)| {
    Ok(match WaitCondition::from(predicate(&mut current)) {
      WaitCondition::Pending => Step::Again((unpoison(cond.wait(current)), predicate)),
      WaitCondition::Ready => Step::Halt(current),
    })
  });

  match outcome {
    Ok(ready) | Err((ready, _)) => ready,
  }
}

#[derive(Debug, Default)]
pub struct Mutex<T>(sync::Mutex<T>);

impl<T> Mutex<T> {
  #[must_use]
  pub const fn new(value: T) -> Self {
    Self(sync::Mutex::new(value))
  }

  pub fn lock(&self) -> MutexGuard<'_, T> {
    unpoison(self.0.lock())
  }

  #[must_use]
  pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
    try_guard(self.0.try_lock())
  }
}

#[derive(Debug, Default)]
pub struct RwLock<T>(sync::RwLock<T>);

impl<T> RwLock<T> {
  #[must_use]
  pub const fn new(value: T) -> Self {
    Self(sync::RwLock::new(value))
  }

  pub fn read(&self) -> RwLockReadGuard<'_, T> {
    unpoison(self.0.read())
  }

  pub fn write(&self) -> RwLockWriteGuard<'_, T> {
    unpoison(self.0.write())
  }

  #[must_use]
  pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>> {
    try_guard(self.0.try_read())
  }

  #[must_use]
  pub fn try_write(&self) -> Option<RwLockWriteGuard<'_, T>> {
    try_guard(self.0.try_write())
  }

  pub fn get_mut(&mut self) -> &mut T {
    unpoison(self.0.get_mut())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use core::cell::Cell;
  use std::panic::catch_unwind;

  #[test]
  fn waiting_rechecks_the_predicate_after_reacquiring_a_poisoned_mutex() {
    let ready = Mutex::new(false);
    let changed = Condvar::new();
    let panicked = catch_unwind(|| {
      let _guard = ready.lock();
      panic!("poison the mutex");
    });
    assert!(matches!(panicked, Err(_panic_payload)));

    let guard = ready.lock();
    std::thread::scope(|scope| {
      scope.spawn(|| {
        *ready.lock() = true;
        changed.notify_one();
      });
      let checks = Cell::new(0_u32);
      let ready_guard = wait_while(&changed, guard, |state| {
        checks.set(checks.get().within_limits_add(1));
        !*state
      });

      assert!(*ready_guard);
      assert!(checks.get() >= 2);
    });
  }
}
