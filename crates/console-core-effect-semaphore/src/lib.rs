//! Nonblocking admission with automatic return when a permit leaves scope.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;
use core::num::NonZeroU32;
use core::sync::atomic::{AtomicU32, Ordering};

pub struct Semaphore(AtomicU32);

#[derive(Debug, PartialEq, Eq)]
pub struct Busy;

#[must_use]
pub struct Permit<'a> {
  owner: &'a Semaphore,
  count: NonZeroU32,
}

impl Drop for Permit<'_> {
  fn drop(&mut self) {
    self.owner.0.fetch_add(self.count.get(), Ordering::SeqCst);
  }
}

impl Semaphore {
  pub const fn new(capacity: u32) -> Result<Self, console_core_state_machine::Never> {
    Ok(Self(AtomicU32::new(capacity)))
  }

  #[doc = "One attempt, including under contention. Retry policy belongs to the caller."]
  #[must_use = "admission is attempted when the effect runs"]
  pub fn acquire<'a>(count: NonZeroU32) -> impl Effect<Permit<'a>, Busy, &'a Self> {
    move |owner: &mut &'a Self| {
      let available = owner.0.load(Ordering::SeqCst);
      let left = available.checked_sub(count.get()).ok_or(Busy)?;
      owner
        .0
        .compare_exchange(available, left, Ordering::SeqCst, Ordering::SeqCst)
        .map_err(|_| Busy)?;
      Ok(Permit { owner, count })
    }
  }
}
