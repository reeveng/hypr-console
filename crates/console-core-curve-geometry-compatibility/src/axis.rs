//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Point, Size, Vec2};

#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash)]
pub enum Axis {
  Horizontal,
  Vertical,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Axis preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Axis with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Axis coordinates and curve parameters as f64"
  )
)]
impl Axis {
  #[inline]
  #[must_use]
  pub const fn cross(self) -> Self {
    match self {
      Self::Horizontal => Self::Vertical,
      Self::Vertical => Self::Horizontal,
    }
  }

  #[inline]
  #[must_use]
  pub const fn pack_point(self, axis_value: f64, cross_value: f64) -> Point {
    match self {
      Self::Horizontal => Point::new(axis_value, cross_value),
      Self::Vertical => Point::new(cross_value, axis_value),
    }
  }

  #[inline]
  #[must_use]
  pub const fn pack_size(self, axis_value: f64, cross_value: f64) -> Size {
    match self {
      Self::Horizontal => Size::new(axis_value, cross_value),
      Self::Vertical => Size::new(cross_value, axis_value),
    }
  }

  #[inline]
  #[must_use]
  pub const fn pack_vec2(self, axis_value: f64, cross_value: f64) -> Vec2 {
    match self {
      Self::Horizontal => Vec2::new(axis_value, cross_value),
      Self::Vertical => Vec2::new(cross_value, axis_value),
    }
  }

  #[inline]
  #[must_use]
  pub const fn pack_xy(self, axis_value: f64, cross_value: f64) -> (f64, f64) {
    match self {
      Self::Horizontal => (axis_value, cross_value),
      Self::Vertical => (cross_value, axis_value),
    }
  }
}
