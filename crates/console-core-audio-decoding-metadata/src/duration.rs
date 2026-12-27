//! Stream clocks round to the same millisecond boundary in every container.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_time::Duration;

use crate::fault::Malformed;

pub(crate) struct Interval {
  pub(crate) units: u64,
  pub(crate) per_second: u64,
}

pub(crate) fn rounded(interval: Interval) -> Result<Duration, Malformed> {
  let numerator = interval
    .units
    .within_limits_multiply(1000)
    .within_limits_add(interval.per_second.wrapping_div(2));
  let milliseconds = numerator
    .checked_div(interval.per_second)
    .ok_or(Malformed::Properties)?;

  Ok(Duration::from_millis(milliseconds))
}
