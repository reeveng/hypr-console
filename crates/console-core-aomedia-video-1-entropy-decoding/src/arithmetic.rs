//! Integer transforms shared by the AV1 syntax and range readers.

use core::{
  cmp::Ordering,
  ffi::{c_int, c_uint},
};

#[inline]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the signed exponent including the zero sentinel is used directly in codec shift expressions"
  )
)]
pub fn ulog2(value: c_uint) -> c_int {
  31_i32.wrapping_sub(value.leading_zeros().cast_signed())
}

#[inline]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the entropy readers use the recentered value directly in the decoded range arithmetic"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  expect(
    explicit024_no_swappable_params,
    reason = "the entropy readers follow dav1d's inverse recenter order of reference followed by value"
  )
)]
pub fn inv_recenter(reference: c_uint, value: c_uint) -> c_uint {
  match (value.cmp(&reference.wrapping_shl(1)), value & 1) {
    (Ordering::Greater, _) => value,
    (_, 0) => value.wrapping_shr(1).wrapping_add(reference),
    _ => reference.wrapping_sub(value.wrapping_add(1).wrapping_shr(1)),
  }
}
