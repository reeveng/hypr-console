//! Fixed-window admission and sliding-window reservations use the caller's
//! monotonic clock. Accepted work spends a credit even if it later fails.
#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::Never;
use console_core_state_machine::portable::Effect;
use console_core_time::{Duration, DurationArithmetic};
use core::cmp::Ordering;
use core::num::NonZeroU32;

mod sliding;
pub use sliding::{ReservationError, SlidingWindow};

#[derive(Clone, Copy)]
pub struct Window {
  limit: NonZeroU32,
  period: Duration,
  started: Duration,
  last: Duration,
  left: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
  ClockReversed,
  Wait(Duration),
}

#[derive(Debug, PartialEq, Eq)]
pub struct EmptyPeriod;

impl Window {
  pub fn new(limit: NonZeroU32, period: Duration, now: Duration) -> Result<Self, EmptyPeriod> {
    (!period.is_zero()).then_some(()).ok_or(EmptyPeriod)?;
    Ok(Self {
      limit,
      period,
      started: now,
      last: now,
      left: limit.get(),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn admit(now: Duration) -> impl Effect<(), Refused, Self> {
    move |state: &mut Self| {
      (now >= state.last)
        .then_some(())
        .ok_or(Refused::ClockReversed)?;
      state.last = now;
      let elapsed = now.within_limits_subtract(state.started);

      match elapsed.cmp(&state.period) {
        Ordering::Less => {}
        Ordering::Greater | Ordering::Equal => {
          state.left = state.limit.get();
          state.started = now;
        }
      }

      let left = state
        .left
        .checked_sub(1)
        .ok_or(Refused::Wait(state.period.within_limits_subtract(elapsed)))?;
      state.left = left;
      Ok(())
    }
  }

  pub fn remaining(&self) -> Result<u32, Never> {
    Ok(self.left)
  }
}
