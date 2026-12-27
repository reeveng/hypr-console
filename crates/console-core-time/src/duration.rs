//! Nonnegative spans with nanosecond precision and conversion from numeric seconds.

use console_core_never::Never;
use core::cmp::Ordering;
use core::ops::Sub;

pub type Duration = core::time::Duration;

pub trait DurationArithmetic: Sized {
  #[must_use]
  fn within_limits_add(self, amount: Self) -> Self;

  #[must_use]
  fn within_limits_subtract(self, amount: Self) -> Self;

  #[must_use]
  fn within_limits_multiply(self, factor: u32) -> Self;
}

impl DurationArithmetic for Duration {
  fn within_limits_add(self, amount: Self) -> Self {
    let Ok(total) = WithinLimitsDuration(self).add(amount);
    total
  }

  fn within_limits_subtract(self, amount: Self) -> Self {
    self.saturating_sub(amount)
  }

  fn within_limits_multiply(self, factor: u32) -> Self {
    let Ok(product) = WithinLimitsDuration(self).multiply(factor);
    product
  }
}

pub trait ElapsedTime: Sized {
  #[must_use]
  fn time_since_or_zero(self, start: Self) -> Duration;
}

impl<Time: Ord + Sub<Output = Duration>> ElapsedTime for Time {
  fn time_since_or_zero(self, start: Self) -> Duration {
    match self.cmp(&start) {
      Ordering::Greater => self - start,
      Ordering::Less | Ordering::Equal => Duration::ZERO,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WithinLimitsDuration(pub Duration);

impl WithinLimitsDuration {
  pub const fn add(self, amount: Duration) -> Result<Duration, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn multiply(self, factor: u32) -> Result<Duration, Never> {
    Ok(self.0.saturating_mul(factor))
  }
}

impl From<f64> for WithinLimitsDuration {
  fn from(seconds: f64) -> Self {
    Self(match Duration::try_from_secs_f64(seconds) {
      Ok(span) => span,
      Err(_out_of_range) => match seconds.partial_cmp(&0.0) {
        Some(Ordering::Greater) => Duration::MAX,
        Some(Ordering::Equal | Ordering::Less) | None => Duration::ZERO,
      },
    })
  }
}

#[cfg(test)]
mod tests {
  extern crate std;
  use super::{Duration, DurationArithmetic, ElapsedTime, WithinLimitsDuration};

  #[test]
  fn durations_keep_their_limits() {
    assert_eq!(Duration::MAX.within_limits_multiply(2), Duration::MAX);
    assert_eq!(
      Duration::MAX.within_limits_add(Duration::from_secs(1)),
      Duration::MAX
    );
    assert_eq!(
      Duration::ZERO.within_limits_subtract(Duration::from_secs(1)),
      Duration::ZERO
    );
  }

  #[test]
  fn elapsed_time_stops_at_zero_when_clocks_are_reversed() -> std::io::Result<()> {
    let start = std::time::Instant::now();
    let end = start
      .checked_add(Duration::from_secs(2))
      .ok_or_else(|| std::io::Error::other("the clock cannot represent two seconds from now"))?;
    assert_eq!(end.time_since_or_zero(start), Duration::from_secs(2));
    assert_eq!(start.time_since_or_zero(start), Duration::ZERO);
    assert_eq!(start.time_since_or_zero(end), Duration::ZERO);
    Ok(())
  }

  #[test]
  fn seconds_outside_the_range_use_zero_or_the_longest_duration() {
    assert_eq!(
      WithinLimitsDuration::from(0.02).0,
      Duration::from_millis(20)
    );
    assert_eq!(WithinLimitsDuration::from(f64::INFINITY).0, Duration::MAX);
    assert_eq!(WithinLimitsDuration::from(1e300).0, Duration::MAX);
    assert_eq!(WithinLimitsDuration::from(-1.0).0, Duration::ZERO);
    assert_eq!(WithinLimitsDuration::from(f64::NAN).0, Duration::ZERO);
  }
}
