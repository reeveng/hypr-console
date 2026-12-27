//! Arithmetic that stops at the nearest limit instead of starting over.
//!
//! For example, subtracting five from an unsigned count of three gives zero.
//! The same subtraction on a signed number gives negative two. A result above
//! the largest possible value stays at that largest value.
//! Division still requires a nonzero divisor. Dividing the smallest signed
//! number by negative one returns the largest signed number.
//!
//! Use `WithinLimits(value)` for constants, where Rust requires an inherent
//! method. Duration and clock operations live in `console-core-time`.

#![no_std]
#![forbid(unsafe_code)]

/// The original value when a range check fails.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutsideRange<T>(pub T);

/// Validate without clamping. The bounds determine whether each endpoint is accepted.
pub fn checked_in<T: Copy + PartialOrd>(
  value: T,
  bounds: impl core::ops::RangeBounds<T>,
) -> Result<T, OutsideRange<T>> {
  bounds.contains(&value).then_some(value).ok_or(OutsideRange(value))
}

mod constants;
mod operations;

pub use constants::WithinLimits;
pub use operations::*;

use console_core_application_programming_interface_compatibility::{NativeOffset, NativeSize};
use core::num::NonZero;

impl SignedChange<i8> for u8 {
  #[inline]
  fn within_limits_add_signed(self, change: i8) -> Self {
    self.saturating_add_signed(change)
  }
}

impl WithinLimitsAdd<u8> for NonZero<u8> {
  #[inline]
  fn within_limits_add(self, amount: u8) -> Self {
    self.saturating_add(amount)
  }
}

impl SignedChange<i16> for u16 {
  #[inline]
  fn within_limits_add_signed(self, change: i16) -> Self {
    self.saturating_add_signed(change)
  }
}

impl WithinLimitsAdd<u16> for NonZero<u16> {
  #[inline]
  fn within_limits_add(self, amount: u16) -> Self {
    self.saturating_add(amount)
  }
}

impl SignedChange<i32> for u32 {
  #[inline]
  fn within_limits_add_signed(self, change: i32) -> Self {
    self.saturating_add_signed(change)
  }
}

impl WithinLimitsAdd<u32> for NonZero<u32> {
  #[inline]
  fn within_limits_add(self, amount: u32) -> Self {
    self.saturating_add(amount)
  }
}

impl SignedChange<i64> for u64 {
  #[inline]
  fn within_limits_add_signed(self, change: i64) -> Self {
    self.saturating_add_signed(change)
  }
}

impl WithinLimitsAdd<u64> for NonZero<u64> {
  #[inline]
  fn within_limits_add(self, amount: u64) -> Self {
    self.saturating_add(amount)
  }
}

impl SignedChange<i128> for u128 {
  #[inline]
  fn within_limits_add_signed(self, change: i128) -> Self {
    self.saturating_add_signed(change)
  }
}

impl WithinLimitsAdd<u128> for NonZero<u128> {
  #[inline]
  fn within_limits_add(self, amount: u128) -> Self {
    self.saturating_add(amount)
  }
}

impl SignedChange<NativeOffset> for NativeSize {
  #[inline]
  fn within_limits_add_signed(self, change: NativeOffset) -> Self {
    self.saturating_add_signed(change)
  }
}

impl WithinLimitsAdd<NativeSize> for NonZero<NativeSize> {
  #[inline]
  fn within_limits_add(self, amount: NativeSize) -> Self {
    self.saturating_add(amount)
  }
}

impl WithinLimitsPower for u8 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for u16 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for u32 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for u64 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for u128 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NativeSize {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for i8 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for i16 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for i32 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for i64 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for i128 {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NativeOffset {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NonZero<u8> {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NonZero<u16> {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NonZero<u32> {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NonZero<u64> {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NonZero<u128> {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

impl WithinLimitsPower for NonZero<NativeSize> {
  #[inline]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self {
    self.saturating_pow(exponent)
  }
}

#[cfg(test)]
mod tests;
