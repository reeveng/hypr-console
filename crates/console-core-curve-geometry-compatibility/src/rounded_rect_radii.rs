//! A description of the radii for each corner of a rounded rectangle.
//!
//! Copyright 2021 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::convert::From;

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply RoundedRectRadii coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RoundedRectRadii {
  pub top_left: f64,
  pub top_right: f64,
  pub bottom_right: f64,
  pub bottom_left: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "RoundedRectRadii preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "RoundedRectRadii preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call RoundedRectRadii with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply RoundedRectRadii coordinates and curve parameters as f64"
  )
)]
impl RoundedRectRadii {
  #[inline(always)]
  #[must_use]
  pub const fn new(top_left: f64, top_right: f64, bottom_right: f64, bottom_left: f64) -> Self {
    RoundedRectRadii {
      top_left,
      top_right,
      bottom_right,
      bottom_left,
    }
  }

  #[inline(always)]
  #[must_use]
  pub const fn from_single_radius(radius: f64) -> Self {
    RoundedRectRadii {
      top_left: radius,
      top_right: radius,
      bottom_right: radius,
      bottom_left: radius,
    }
  }

  #[must_use]
  pub const fn abs(&self) -> Self {
    RoundedRectRadii::new(
      self.top_left.abs(),
      self.top_right.abs(),
      self.bottom_right.abs(),
      self.bottom_left.abs(),
    )
  }

  #[must_use]
  pub const fn clamp(&self, max: f64) -> Self {
    RoundedRectRadii::new(
      self.top_left.min(max),
      self.top_right.min(max),
      self.bottom_right.min(max),
      self.bottom_left.min(max),
    )
  }

  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (
        self.top_left.is_finite(),
        self.top_right.is_finite(),
        self.bottom_right.is_finite(),
        self.bottom_left.is_finite()
      ),
      (true, true, true, true)
    )
  }

  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!(
      (
        self.top_left.is_nan(),
        self.top_right.is_nan(),
        self.bottom_right.is_nan(),
        self.bottom_left.is_nan()
      ),
      (false, false, false, false)
    )
  }

  #[must_use]
  pub const fn as_single_radius(&self) -> Option<f64> {
    let epsilon = 1e-9;

    match (
      (self.top_left - self.top_right).abs() < epsilon,
      (self.top_right - self.bottom_right).abs() < epsilon,
      (self.bottom_right - self.bottom_left).abs() < epsilon,
    ) {
      (true, true, true) => Some(self.top_left),
      _ => None,
    }
  }
}

impl From<f64> for RoundedRectRadii {
  #[inline(always)]
  fn from(radius: f64) -> Self {
    RoundedRectRadii::from_single_radius(radius)
  }
}

impl From<(f64, f64, f64, f64)> for RoundedRectRadii {
  #[inline(always)]
  fn from(radii: (f64, f64, f64, f64)) -> Self {
    RoundedRectRadii::new(radii.0, radii.1, radii.2, radii.3)
  }
}
