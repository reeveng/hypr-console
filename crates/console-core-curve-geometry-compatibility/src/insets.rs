//! A description of the distances between the edges of two rectangles.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_never::Never;
use core::ops::{Add, Div, Mul, Neg, Sub};

use crate::{Rect, Size};

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Insets coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Insets {
  pub x0: f64,
  pub y0: f64,
  pub x1: f64,
  pub y1: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Insets preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Insets preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Insets with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Insets coordinates and curve parameters as f64"
  )
)]
impl Insets {
  pub const ZERO: Insets = Insets::uniform(0.);

  #[inline(always)]
  #[must_use]
  pub const fn uniform(d: f64) -> Insets {
    let Ok(edges) = console_core_geometry::Insets::uniform(d);
    let Ok(answer) = Self::from_edges(edges);
    answer
  }

  #[inline(always)]
  #[must_use]
  pub const fn uniform_xy(x: f64, y: f64) -> Insets {
    let Ok(edges) = console_core_geometry::Insets::by_axis(console_core_geometry::Size {
      width: x,
      height: y,
    });
    let Ok(answer) = Self::from_edges(edges);
    answer
  }

  #[inline(always)]
  #[must_use]
  pub const fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Insets {
    Insets { x0, y0, x1, y1 }
  }

  #[inline]
  #[must_use]
  pub const fn x_value(self) -> f64 {
    let Ok(edges) = self.edges();
    let Ok(size) = edges.size();
    size.width
  }

  #[inline]
  #[must_use]
  pub const fn y_value(self) -> f64 {
    let Ok(edges) = self.edges();
    let Ok(size) = edges.size();
    size.height
  }

  #[must_use]
  pub const fn size(self) -> Size {
    let Ok(edges) = self.edges();
    let Ok(size) = edges.size();
    Size::new(size.width, size.height)
  }

  #[must_use]
  pub const fn are_nonnegative(self) -> bool {
    let Insets { x0, y0, x1, y1 } = self;

    matches!(
      (x0 >= 0.0, y0 >= 0.0, x1 >= 0.0, y1 >= 0.0),
      (true, true, true, true)
    )
  }

  #[must_use]
  pub const fn nonnegative(self) -> Insets {
    let Ok(offsets) = self.edges();
    let Ok(edges) = offsets.nonnegative();
    let Ok(answer) = Self::from_edges(edges);
    answer
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (
        self.x0.is_finite(),
        self.y0.is_finite(),
        self.x1.is_finite(),
        self.y1.is_finite()
      ),
      (true, true, true, true)
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!(
      (
        self.x0.is_nan(),
        self.y0.is_nan(),
        self.x1.is_nan(),
        self.y1.is_nan()
      ),
      (false, false, false, false)
    )
  }

  #[must_use]
  pub const fn min(self, other: Insets) -> Self {
    let Ok(offsets) = self.edges();
    let Ok(limit) = other.edges();
    let Ok(edges) = offsets.min(limit);
    let Ok(answer) = Self::from_edges(edges);
    answer
  }

  #[must_use]
  pub const fn max(self, other: Insets) -> Self {
    let Ok(offsets) = self.edges();
    let Ok(limit) = other.edges();
    let Ok(edges) = offsets.max(limit);
    let Ok(answer) = Self::from_edges(edges);
    answer
  }
}

impl Insets {
  const fn edges(self) -> Result<console_core_geometry::Insets<f64>, Never> {
    Ok(console_core_geometry::Insets {
      left: self.x0,
      top: self.y0,
      right: self.x1,
      bottom: self.y1,
    })
  }

  const fn from_edges(edges: console_core_geometry::Insets<f64>) -> Result<Self, Never> {
    Ok(Self::new(edges.left, edges.top, edges.right, edges.bottom))
  }
}

impl From<Insets> for console_core_geometry::Insets<f64> {
  fn from(insets: Insets) -> Self {
    let Ok(edges) = insets.edges();
    edges
  }
}

impl From<console_core_geometry::Insets<f64>> for Insets {
  fn from(edges: console_core_geometry::Insets<f64>) -> Self {
    let Ok(answer) = Self::from_edges(edges);
    answer
  }
}

impl Neg for Insets {
  type Output = Insets;

  #[inline]
  fn neg(self) -> Insets {
    Insets::new(-self.x0, -self.y0, -self.x1, -self.y1)
  }
}

impl Add<Insets> for Insets {
  type Output = Insets;

  fn add(self, other: Insets) -> Self::Output {
    Insets {
      x0: self.x0 + other.x0,
      x1: self.x1 + other.x1,
      y0: self.y0 + other.y0,
      y1: self.y1 + other.y1,
    }
  }
}

impl Sub<Insets> for Insets {
  type Output = Insets;

  fn sub(self, other: Insets) -> Self::Output {
    Insets {
      x0: self.x0 - other.x0,
      x1: self.x1 - other.x1,
      y0: self.y0 - other.y0,
      y1: self.y1 - other.y1,
    }
  }
}

impl Add<Rect> for Insets {
  type Output = Rect;

  #[inline]
  fn add(self, other: Rect) -> Rect {
    let Ok(edges) = self.edges();
    let Ok(bounds) = other.bounds().expanded_by(edges);
    Rect::from_bounds(bounds)
  }
}

impl Add<Insets> for Rect {
  type Output = Rect;

  #[inline]
  fn add(self, other: Insets) -> Rect {
    other + self
  }
}

impl Sub<Rect> for Insets {
  type Output = Rect;

  #[inline]
  fn sub(self, other: Rect) -> Rect {
    other + -self
  }
}

impl Mul<f64> for Insets {
  type Output = Insets;

  fn mul(self, rhs: f64) -> Self::Output {
    Self {
      x0: self.x0 * rhs,
      y0: self.y0 * rhs,
      x1: self.x1 * rhs,
      y1: self.y1 * rhs,
    }
  }
}

impl Div<f64> for Insets {
  type Output = Insets;

  fn div(self, rhs: f64) -> Self::Output {
    Self {
      x0: self.x0 / rhs,
      y0: self.y0 / rhs,
      x1: self.x1 / rhs,
      y1: self.y1 / rhs,
    }
  }
}

impl Sub<Insets> for Rect {
  type Output = Rect;

  #[inline]
  fn sub(self, other: Insets) -> Rect {
    other - self
  }
}

impl From<f64> for Insets {
  #[inline(always)]
  fn from(src: f64) -> Insets {
    Insets::uniform(src)
  }
}

impl From<(f64, f64)> for Insets {
  #[inline(always)]
  fn from(src: (f64, f64)) -> Insets {
    Insets::uniform_xy(src.0, src.1)
  }
}

impl From<(f64, f64, f64, f64)> for Insets {
  #[inline(always)]
  fn from(src: (f64, f64, f64, f64)) -> Insets {
    Insets::new(src.0, src.1, src.2, src.3)
  }
}
