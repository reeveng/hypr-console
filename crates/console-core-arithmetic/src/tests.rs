use super::*;
use core::num::{NonZeroU8, NonZeroU64};

#[test]
fn the_lower_limit_depends_on_the_number_type() {
  assert_eq!(3_u8.within_limits_subtract(5), 0);
  assert_eq!(3_i8.within_limits_subtract(5), -2);
  assert_eq!(i8::MIN.within_limits_subtract(1), i8::MIN);
  assert_eq!(i8::MAX.within_limits_subtract(-1), i8::MAX);
  assert_eq!(3_u8.within_limits_add_signed(-5), 0);
  assert_eq!(u8::MAX.within_limits_add_signed(1), u8::MAX);
}

#[test]
fn both_ends_hold_for_every_pair_of_signed_bytes() {
  for left in i8::MIN..=i8::MAX {
    for right in i8::MIN..=i8::MAX {
      let a = i16::from(left);
      let b = i16::from(right);
      let within = |value: i16| value.clamp(i16::from(i8::MIN), i16::from(i8::MAX));
      assert_eq!(
        i16::from(left.within_limits_add(right)),
        within(a.wrapping_add(b))
      );
      assert_eq!(
        i16::from(left.within_limits_subtract(right)),
        within(a.wrapping_sub(b))
      );
      assert_eq!(
        i16::from(left.within_limits_multiply(right)),
        within(a.wrapping_mul(b))
      );

      match a.checked_div(b) {
        Some(quotient) => assert_eq!(
          i16::from(left.within_limits_divide(right)),
          within(quotient)
        ),
        None => {}
      }
    }
  }
}

#[test]
fn the_smallest_signed_value_has_no_positive_counterpart() {
  assert_eq!(i32::MIN.within_limits_reverse_sign(), i32::MAX);
  assert_eq!(i32::MIN.within_limits_absolute_value(), i32::MAX);
  assert_eq!((-5_i32).within_limits_absolute_value(), 5);
  assert_eq!((-5_i32).within_limits_reverse_sign(), 5);
}

#[test]
fn positive_counts_keep_their_limits() {
  let Ok(frames) = WithinLimits(NonZeroU64::MAX).multiply(NonZeroU64::MAX);
  assert_eq!(frames, NonZeroU64::MAX);
  let maximum = NonZeroU8::MAX;
  assert_eq!(maximum.within_limits_add(1), maximum);
  assert_eq!(maximum.within_limits_raise_to_power(2), maximum);
  assert_eq!(3_u8.within_limits_raise_to_power(6), u8::MAX);
}

#[test]
fn constants_keep_the_same_limits() {
  const COUNT: u8 = {
    let Ok(value) = WithinLimits(3_u8).subtract(5);
    value
  };
  const WIDTH: u8 = {
    let Ok(value) = WithinLimits(128_u8).multiply(2);
    value
  };
  const POSITIVE: NonZeroU8 = {
    let Ok(value) = WithinLimits(NonZeroU8::MIN).add(255);
    value
  };
  const EARLIEST: i8 = {
    let Ok(value) = WithinLimits(-120_i8).subtract_unsigned(10);
    value
  };
  const LATEST: i8 = {
    let Ok(value) = WithinLimits(120_i8).add_unsigned(10);
    value
  };
  assert_eq!(COUNT, 0);
  assert_eq!(WIDTH, u8::MAX);
  assert_eq!(POSITIVE, NonZeroU8::MAX);
  assert_eq!(EARLIEST, i8::MIN);
  assert_eq!(LATEST, i8::MAX);
}

#[test]
fn validation_preserves_the_value_and_respects_the_bounds() {
  use super::{OutsideRange, checked_in};

  assert_eq!(checked_in(1, 1..2), Ok(1));
  assert_eq!(checked_in(2, 1..2), Err(OutsideRange(2)));
  assert_eq!(checked_in(2, 1..=2), Ok(2));
  assert_eq!(checked_in(-1, 0..), Err(OutsideRange(-1)));
  assert!(matches!(checked_in(f64::NAN, 0.0..=1.0), Err(_rejected)));
}

#[test]
fn an_excluded_start_and_an_exhausted_end_reject_equality() {
  use core::ops::Bound::{Excluded, Unbounded};

  let bounds = (Excluded(3), Unbounded);
  assert_eq!(checked_in(3, bounds), Err(OutsideRange(3)));
  assert_eq!(checked_in(4, bounds), Ok(4));

  let mut last = 4..=4;
  assert_eq!(last.next(), Some(4));
  assert_eq!(checked_in(4, last), Err(OutsideRange(4)));
}

#[test]
fn an_unordered_endpoint_fails_even_when_the_other_end_is_unbounded() {
  assert_eq!(checked_in(1.0, ..f64::NAN), Err(OutsideRange(1.0)));
  assert_eq!(checked_in(1.0, f64::NAN..), Err(OutsideRange(1.0)));
  assert_eq!(checked_in(1.0, ..), Ok(1.0));
}
