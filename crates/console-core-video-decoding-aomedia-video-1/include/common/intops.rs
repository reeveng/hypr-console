#![forbid(unsafe_code)]
use crate::include::common::bitdepth::{AsPrimitive, ToPrimitive};
use core::cmp::Ordering;
use std::ffi::c_int;

#[doc = "Clamp to ordered bounds whose conversion into the input type preserves their value."]
#[inline]
#[must_use]
pub fn clip<T, U>(value: T, min: U, max: U) -> U
where
  T: Copy + Ord + TryInto<U> + ToPrimitive<U>,
  U: Copy + Ord + Into<T>,
{
  match value.cmp(&<U as Into<T>>::into(min)) {
    Ordering::Less => min,
    Ordering::Equal | Ordering::Greater => match value.cmp(&<U as Into<T>>::into(max)) {
      Ordering::Greater => max,
      Ordering::Less | Ordering::Equal => value.as_(),
    },
  }
}

#[inline]
#[must_use]
pub fn clip_u8<T>(value: T) -> u8
where
  T: Copy + Ord + From<u8> + TryInto<u8> + ToPrimitive<u8>,
{
  clip(value, u8::MIN, u8::MAX)
}

#[inline]
#[must_use]
pub fn iclip(value: c_int, min: c_int, max: c_int) -> c_int {
  clip(value, min, max)
}

#[inline]
#[must_use]
pub fn apply_sign(value: c_int, sign: c_int) -> c_int {
  match sign {
    i32::MIN..=-1 => value.wrapping_neg(),
    0.. => value,
  }
}

#[inline]
#[must_use]
pub fn apply_sign64(value: c_int, sign: i64) -> c_int {
  match sign {
    i64::MIN..=-1 => value.wrapping_neg(),
    0.. => value,
  }
}

pub use console_core_aomedia_video_1_entropy_decoding::ulog2;
