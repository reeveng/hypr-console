//! A 2D point.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_geometry::Vector2;
use core::fmt;
use core::ops::{Add, AddAssign, Deref, DerefMut, Sub, SubAssign};

use crate::common::FloatExt;
use crate::{Axis, Vec2};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[repr(transparent)]
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(
  feature = "serde",
  derive(serde::Serialize, serde::Deserialize),
  serde(transparent)
)]
pub struct Point(console_core_geometry::Point<f64>);

impl Deref for Point {
  type Target = console_core_geometry::Point<f64>;

  fn deref(&self) -> &Self::Target {
    &self.0
  }
}

impl DerefMut for Point {
  fn deref_mut(&mut self) -> &mut Self::Target {
    &mut self.0
  }
}

impl From<console_core_geometry::Point<f64>> for Point {
  fn from(point: console_core_geometry::Point<f64>) -> Self {
    {
      let Ok(result) = Self::from_coordinates(point);
      result
    }
  }
}

impl From<Point> for console_core_geometry::Point<f64> {
  fn from(point: Point) -> Self {
    {
      let Ok(result) = point.coordinates();
      result
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Point preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Point preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Point with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Point coordinates and curve parameters as f64"
  )
)]
impl Point {
  pub(crate) const fn from_coordinates(
    point: console_core_geometry::Point<f64>,
  ) -> Result<Self, console_core_never::Never> {
    Ok(Self(point))
  }

  pub(crate) const fn coordinates(
    self,
  ) -> Result<console_core_geometry::Point<f64>, console_core_never::Never> {
    Ok(self.0)
  }

  pub const ZERO: Point = Point::new(0., 0.);

  pub const ORIGIN: Point = Point::new(0., 0.);

  #[inline(always)]
  #[must_use]
  pub const fn new(x: f64, y: f64) -> Self {
    Self(console_core_geometry::Point { x, y })
  }

  #[inline(always)]
  #[must_use]
  pub const fn to_vec2(self) -> Vec2 {
    let Ok(vector) = Vector2::from_origin(self.0);
    let Ok(displacement) = Vec2::from_displacement(vector);
    displacement
  }

  #[inline]
  #[must_use]
  pub fn lerp(self, other: Point, t: f64) -> Point {
    let Ok(point) = self.0.interpolate(other.0, t);
    Self(point)
  }

  #[inline]
  #[must_use]
  pub const fn midpoint(self, other: Point) -> Point {
    let Ok(point) = self.0.midpoint(other.0);
    Self(point)
  }

  #[inline]
  #[must_use]
  pub fn distance(self, other: Point) -> f64 {
    (self - other).hypot()
  }

  #[inline]
  #[must_use]
  pub fn distance_squared(self, other: Point) -> f64 {
    let Ok(distance_squared) = self.0.distance_squared(other.0);
    distance_squared
  }

  #[inline]
  #[must_use]
  pub fn round(self) -> Point {
    Point::new(self.0.x.round(), self.0.y.round())
  }

  #[inline]
  #[must_use]
  pub fn ceil(self) -> Point {
    Point::new(self.0.x.ceil(), self.0.y.ceil())
  }

  #[inline]
  #[must_use]
  pub fn floor(self) -> Point {
    Point::new(self.0.x.floor(), self.0.y.floor())
  }

  #[inline]
  #[must_use]
  pub fn expand(self) -> Point {
    Point::new(self.0.x.expand(), self.0.y.expand())
  }

  #[inline]
  #[must_use]
  pub fn trunc(self) -> Point {
    Point::new(self.0.x.trunc(), self.0.y.trunc())
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(self) -> bool {
    matches!((self.0.x.is_finite(), self.0.y.is_finite()), (true, true))
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(self) -> bool {
    !matches!((self.0.x.is_nan(), self.0.y.is_nan()), (false, false))
  }

  #[inline]
  #[must_use]
  pub const fn get_coord(self, axis: Axis) -> f64 {
    match axis {
      Axis::Horizontal => self.0.x,
      Axis::Vertical => self.0.y,
    }
  }

  #[inline]
  pub const fn get_coord_mut(&mut self, axis: Axis) -> &mut f64 {
    match axis {
      Axis::Horizontal => &mut self.0.x,
      Axis::Vertical => &mut self.0.y,
    }
  }

  #[inline]
  pub const fn set_coord(&mut self, axis: Axis, value: f64) {
    match axis {
      Axis::Horizontal => self.0.x = value,
      Axis::Vertical => self.0.y = value,
    }
  }
}

impl From<(f32, f32)> for Point {
  #[inline(always)]
  fn from(v: (f32, f32)) -> Point {
    Self::new(f64::from(v.0), f64::from(v.1))
  }
}

impl From<(f64, f64)> for Point {
  #[inline(always)]
  fn from(v: (f64, f64)) -> Point {
    Self::new(v.0, v.1)
  }
}

impl From<Point> for (f64, f64) {
  #[inline(always)]
  fn from(v: Point) -> (f64, f64) {
    (v.x, v.y)
  }
}

impl Add<Vec2> for Point {
  type Output = Point;

  #[inline]
  fn add(self, other: Vec2) -> Self {
    let Ok(displacement) = other.displacement();
    let Ok(point) = displacement.translated(self.0);

    {
      let Ok(result) = Point::from_coordinates(point);
      result
    }
  }
}

impl AddAssign<Vec2> for Point {
  #[inline]
  fn add_assign(&mut self, other: Vec2) {
    *self = *self + other;
  }
}

impl Sub<Vec2> for Point {
  type Output = Point;

  #[inline]
  fn sub(self, other: Vec2) -> Self {
    Point::new(self.x - other.x, self.y - other.y)
  }
}

impl SubAssign<Vec2> for Point {
  #[inline]
  fn sub_assign(&mut self, other: Vec2) {
    *self = Point::new(self.x - other.x, self.y - other.y);
  }
}

impl Add<(f64, f64)> for Point {
  type Output = Point;

  #[inline]
  fn add(self, (x, y): (f64, f64)) -> Self {
    Point::new(self.x + x, self.y + y)
  }
}

impl AddAssign<(f64, f64)> for Point {
  #[inline]
  fn add_assign(&mut self, (x, y): (f64, f64)) {
    *self = Point::new(self.x + x, self.y + y);
  }
}

impl Sub<(f64, f64)> for Point {
  type Output = Point;

  #[inline]
  fn sub(self, (x, y): (f64, f64)) -> Self {
    Point::new(self.x - x, self.y - y)
  }
}

impl SubAssign<(f64, f64)> for Point {
  #[inline]
  fn sub_assign(&mut self, (x, y): (f64, f64)) {
    *self = Point::new(self.x - x, self.y - y);
  }
}

impl Sub<Point> for Point {
  type Output = Vec2;

  #[inline]
  fn sub(self, other: Point) -> Vec2 {
    let Ok(vector) = Vector2::<f64>::between([other.0, self.0]);
    let Ok(displacement) = Vec2::from_displacement(vector);
    displacement
  }
}

impl fmt::Debug for Point {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "({:?}, {:?})", self.x, self.y)
  }
}

impl fmt::Display for Point {
  fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
    write!(formatter, "(")?;
    fmt::Display::fmt(&self.x, formatter)?;
    write!(formatter, ", ")?;
    fmt::Display::fmt(&self.y, formatter)?;
    write!(formatter, ")")
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::format;

  #[test]
  fn point_arithmetic() {
    assert_eq!(
      Point::new(0., 0.) - Vec2::new(10., 0.),
      Point::new(-10., 0.)
    );
    assert_eq!(
      Point::new(0., 0.) - Point::new(-5., 101.),
      Vec2::new(5., -101.)
    );
  }

  #[test]
  fn distance() {
    let p1 = Point::new(0., 10.);
    let p2 = Point::new(0., 5.);
    assert_eq!(p1.distance(p2), 5.);

    let p1_2 = Point::new(-11., 1.);
    let p2_2 = Point::new(-7., -2.);
    assert_eq!(p1_2.distance(p2_2), 5.);
  }

  #[test]
  fn display() {
    let p = Point::new(0.12345, 9.87654);
    assert_eq!(format!("{p}"), "(0.12345, 9.87654)");

    assert_eq!(format!("{p:.2}"), "(0.12, 9.88)");
  }
}
