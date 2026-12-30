//! Reserve starts for a serial worker. One owner holds at most N timestamps.

use console_core_state_machine::portable::Effect;
use console_core_time::{Duration, DurationArithmetic};
use core::fmt;

#[derive(Debug, PartialEq, Eq)]
pub enum ReservationError {
  EmptyWindow,
  ClockReversed,
  TimeOverflow,
}

impl fmt::Display for ReservationError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(match self {
      Self::EmptyWindow => "the reservation window needs capacity and a positive period",
      Self::ClockReversed => "the reservation clock moved backwards",
      Self::TimeOverflow => "the next reservation exceeds the clock range",
    })
  }
}

impl core::error::Error for ReservationError {}

pub struct SlidingWindow<const N: usize> {
  period: Duration,
  last: Duration,
  starts: [Option<Duration>; N],
}

impl<const N: usize> SlidingWindow<N> {
  pub fn new(period: Duration) -> Result<Self, ReservationError> {
    match (N, period) {
      (0, _) | (_, Duration::ZERO) => Err(ReservationError::EmptyWindow),
      _ => Ok(Self {
        period,
        last: Duration::ZERO,
        starts: [None; N],
      }),
    }
  }

  #[doc = "Reserve the earliest start respecting both the schedule and the previous N reservations."]
  #[doc = "Return the delay from now. Cancellation spends the reservation. Refusal leaves state intact."]
  #[must_use = "the reservation is charged only when the effect runs"]
  pub fn reserve(
    now: Duration,
    minimum: Duration,
  ) -> impl Effect<Duration, ReservationError, Self> {
    move |window: &mut Self| {
      let delay = window.delay(now, minimum)?;
      let start = now
        .checked_add(delay)
        .ok_or(ReservationError::TimeOverflow)?;
      let mut next = Some(start);

      for slot in &mut window.starts {
        core::mem::swap(slot, &mut next);
      }

      window.last = now;
      Ok(delay)
    }
  }

  fn delay(&self, now: Duration, minimum: Duration) -> Result<Duration, ReservationError> {
    (now >= self.last)
      .then_some(())
      .ok_or(ReservationError::ClockReversed)?;

    let newest = self.starts.first().copied().flatten();
    let previous = newest.map_or(Duration::ZERO, |start| start.within_limits_subtract(now));
    let available = match self.starts.last() {
      Some(Some(oldest)) => oldest
        .checked_add(self.period)
        .ok_or(ReservationError::TimeOverflow)?,
      Some(None) => Duration::ZERO,
      None => return Err(ReservationError::EmptyWindow),
    };
    Ok(
      minimum
        .max(previous)
        .max(available.within_limits_subtract(now)),
    )
  }
}
