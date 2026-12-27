//! The freestanding browser also compiles this module directly.
//! Rust's number wrapper uses each integer's own limits for every operation.

use core::num::Saturating;
use core::ops::{Add, Div, Mul, Neg, Sub};

pub trait WithinLimitsAdd<Amount = Self>: Sized {
  #[must_use]
  fn within_limits_add(self, amount: Amount) -> Self;
}

pub trait WithinLimitsSubtract: Sized {
  #[must_use]
  fn within_limits_subtract(self, amount: Self) -> Self;
}

pub trait WithinLimitsMultiply<Factor = Self>: Sized {
  #[must_use]
  fn within_limits_multiply(self, factor: Factor) -> Self;
}

pub trait WithinLimitsDivide: Sized {
  #[must_use]
  fn within_limits_divide(self, divisor: Self) -> Self;
}

pub trait WithinLimitsPower: Sized {
  #[must_use]
  fn within_limits_raise_to_power(self, exponent: u32) -> Self;
}

pub trait SignedChange<Change>: Sized {
  #[must_use]
  fn within_limits_add_signed(self, change: Change) -> Self;
}

pub trait SignedValue: Sized {
  #[must_use]
  fn within_limits_reverse_sign(self) -> Self;

  #[must_use]
  fn within_limits_absolute_value(self) -> Self;
}

impl<T> WithinLimitsAdd for T
where
  Saturating<T>: Add<Output = Saturating<T>>,
{
  #[inline]
  fn within_limits_add(self, amount: Self) -> Self {
    (Saturating(self) + Saturating(amount)).0
  }
}

impl<T> WithinLimitsSubtract for T
where
  Saturating<T>: Sub<Output = Saturating<T>>,
{
  #[inline]
  fn within_limits_subtract(self, amount: Self) -> Self {
    (Saturating(self) - Saturating(amount)).0
  }
}

impl<T> WithinLimitsMultiply for T
where
  Saturating<T>: Mul<Output = Saturating<T>>,
{
  #[inline]
  fn within_limits_multiply(self, factor: Self) -> Self {
    (Saturating(self) * Saturating(factor)).0
  }
}

impl<T> WithinLimitsDivide for T
where
  Saturating<T>: Div<Output = Saturating<T>>,
{
  #[inline]
  fn within_limits_divide(self, divisor: Self) -> Self {
    (Saturating(self) / Saturating(divisor)).0
  }
}

impl<T: Copy + Ord> SignedValue for T
where
  Saturating<T>: Neg<Output = Saturating<T>>,
{
  #[inline]
  fn within_limits_reverse_sign(self) -> Self {
    (-Saturating(self)).0
  }

  #[inline]
  fn within_limits_absolute_value(self) -> Self {
    self.max(self.within_limits_reverse_sign())
  }
}
