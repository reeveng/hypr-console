//! Nonnegative spans with nanosecond precision and conversion from numeric seconds.

use core::cmp::Ordering;

pub type Duration = core::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaturatingDuration(pub Duration);

impl From<f64> for SaturatingDuration {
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
  use super::{Duration, SaturatingDuration};

  #[test]
  fn a_span_in_seconds_saturates_rather_than_falling_over() {
    assert_eq!(SaturatingDuration::from(0.02).0, Duration::from_millis(20));
    assert_eq!(SaturatingDuration::from(f64::INFINITY).0, Duration::MAX);
    assert_eq!(SaturatingDuration::from(1e300).0, Duration::MAX);
    assert_eq!(SaturatingDuration::from(-1.0).0, Duration::ZERO);
    assert_eq!(SaturatingDuration::from(f64::NAN).0, Duration::ZERO);
  }
}
