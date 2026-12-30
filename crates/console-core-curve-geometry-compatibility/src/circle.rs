//! Implementation of circle shape.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::cmp::Ordering::{Equal, Greater, Less};
use core::{
  f64::consts::{FRAC_PI_2, PI},
  iter,
  ops::{Add, Mul, Sub},
};

use console_core_geometry::Containment;

use crate::{Affine, Arc, ArcAppendIter, Ellipse, PathEl, Point, Rect, Shape, Vec2};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Circle coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Circle {
  pub center: Point,
  pub radius: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Circle preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Circle preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Circle with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Circle coordinates and curve parameters as f64"
  )
)]
impl Circle {
  #[inline(always)]
  #[must_use]
  pub fn new(center: impl Into<Point>, radius: f64) -> Circle {
    Circle {
      center: Into::<crate::Point>::into(center),
      radius,
    }
  }

  #[inline(always)]
  #[must_use]
  pub fn segment(self, inner_radius: f64, start_angle: f64, sweep_angle: f64) -> CircleSegment {
    CircleSegment {
      center: self.center,
      outer_radius: self.radius,
      inner_radius,
      start_angle,
      sweep_angle,
    }
  }

  #[inline]
  #[must_use]
  pub fn is_finite(&self) -> bool {
    matches!(
      (self.center.is_finite(), self.radius.is_finite()),
      (true, true)
    )
  }

  #[inline]
  #[must_use]
  pub fn is_nan(&self) -> bool {
    !matches!((self.center.is_nan(), self.radius.is_nan()), (false, false))
  }
}

impl From<Circle> for console_core_geometry::Circle<f64> {
  fn from(circle: Circle) -> Self {
    Self {
      center: console_core_geometry::Point::from(circle.center),
      radius: circle.radius,
    }
  }
}

impl From<console_core_geometry::Circle<f64>> for Circle {
  fn from(circle: console_core_geometry::Circle<f64>) -> Self {
    Self {
      center: Point::from(circle.center),
      radius: circle.radius,
    }
  }
}

impl Add<Vec2> for Circle {
  type Output = Circle;

  #[inline]
  fn add(self, v: Vec2) -> Circle {
    Circle {
      center: self.center + v,
      radius: self.radius,
    }
  }
}

impl Sub<Vec2> for Circle {
  type Output = Circle;

  #[inline]
  fn sub(self, v: Vec2) -> Circle {
    Circle {
      center: self.center - v,
      radius: self.radius,
    }
  }
}

impl Mul<Circle> for Affine {
  type Output = Ellipse;

  fn mul(self, other: Circle) -> Self::Output {
    self * Ellipse::from(other)
  }
}

#[doc(hidden)]
struct CircleStep<T> {
  angle: T,
  arm: T,
}

pub struct CirclePathIter {
  circle: Circle,
  step: CircleStep<f64>,
  ix: u32,
  n: u32,
}

impl Shape for Circle {
  type PathElementsIter<'iter> = CirclePathIter;

  fn path_elements(&self, tolerance: f64) -> CirclePathIter {
    let scaled_err = self.radius.abs() / tolerance;
    let (n, arm_len) = match (scaled_err).partial_cmp(&(1.0 / 1.9608e-4)) {
      Some(Less) => (4, 0.551915024494),
      Some(Equal | Greater) | None => {
        let Ok(n) = ::console_core_number_conversion::toward_zero_u32(
          (1.1163 * scaled_err).powf(1.0 / 6.0).ceil(),
        );

        let arm_len = (4.0 / 3.0) * (FRAC_PI_2 / (f64::from(n))).tan();
        (n, arm_len)
      }
    };
    CirclePathIter {
      circle: *self,
      step: CircleStep {
        angle: 2.0 * PI / f64::from(n),
        arm: arm_len,
      },
      ix: 0,
      n,
    }
  }

  #[inline]
  fn area(&self) -> f64 {
    let Ok(area) = console_core_geometry::Circle::from(*self).area();
    area
  }

  #[inline]
  fn perimeter(&self, _accuracy: f64) -> f64 {
    let Ok(perimeter) = console_core_geometry::Circle::from(*self).perimeter();
    perimeter
  }

  fn winding(&self, pt: Point) -> i32 {
    let Ok(containment) =
      console_core_geometry::Circle::from(*self).contains(console_core_geometry::Point::from(pt));

    match containment {
      Containment::Inside => 1,
      Containment::Outside => 0,
    }
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    let Ok(bounds) = console_core_geometry::Circle::from(*self).bounds();
    Rect::from_bounds(bounds)
  }

  #[inline(always)]
  fn as_circle(&self) -> Option<Circle> {
    Some(*self)
  }
}

impl Iterator for CirclePathIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let ix = self.ix;
    let next = ix.checked_add(1)?;
    self.ix = next;

    match (ix, ix.cmp(&self.n), ix == self.n.wrapping_add(1)) {
      (0, _, _) => Some(PathEl::MoveTo(
        self.circle.center + Vec2::new(self.circle.radius, 0.0),
      )),
      (_, Less | Equal, _) => {
        let Ok(curve) = self.segment(ix);
        Some(curve)
      }
      (_, Greater, true) => Some(PathEl::ClosePath),
      (_, Greater, false) => None,
    }
  }
}

impl CirclePathIter {
  fn segment(&self, ix: u32) -> Result<PathEl, console_core_never::Never> {
    let a = self.step.arm;
    let r = self.circle.radius;
    let (x, y) = <(f64, f64)>::from(self.circle.center);
    let end = self.step.angle * f64::from(ix);
    let (s0, c0) = (end - self.step.angle).sin_cos();
    let (s1, c1) = match ix.cmp(&self.n) {
      Equal => (0.0, 1.0),
      Less | Greater => end.sin_cos(),
    };
    Ok(PathEl::CurveTo(
      Point::new(x + r * (c0 - a * s0), y + r * (s0 + a * c0)),
      Point::new(x + r * (c1 + a * s1), y + r * (s1 - a * c1)),
      Point::new(x + r * c1, y + r * s1),
    ))
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply CircleSegment coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CircleSegment {
  pub center: Point,
  pub outer_radius: f64,
  pub inner_radius: f64,
  pub start_angle: f64,
  pub sweep_angle: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "CircleSegment preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "CircleSegment preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call CircleSegment with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply CircleSegment coordinates and curve parameters as f64"
  )
)]
impl CircleSegment {
  #[inline(always)]
  #[must_use]
  pub fn new(
    center: impl Into<Point>,
    outer_radius: f64,
    inner_radius: f64,
    start_angle: f64,
    sweep_angle: f64,
  ) -> Self {
    CircleSegment {
      center: Into::<crate::Point>::into(center),
      outer_radius,
      inner_radius,
      start_angle,
      sweep_angle,
    }
  }

  #[must_use]
  #[inline(always)]
  pub fn outer_arc(&self) -> Arc {
    Arc {
      center: self.center,
      radii: Vec2::new(self.outer_radius, self.outer_radius),
      start_angle: self.start_angle,
      sweep_angle: self.sweep_angle,
      x_rotation: 0.0,
    }
  }

  #[must_use]
  #[inline]
  pub fn inner_arc(&self) -> Arc {
    Arc {
      center: self.center,
      radii: Vec2::new(self.inner_radius, self.inner_radius),
      start_angle: self.start_angle + self.sweep_angle,
      sweep_angle: -self.sweep_angle,
      x_rotation: 0.0,
    }
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (
        self.center.is_finite(),
        self.outer_radius.is_finite(),
        self.inner_radius.is_finite(),
        self.start_angle.is_finite(),
        self.sweep_angle.is_finite()
      ),
      (true, true, true, true, true)
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!(
      (
        self.center.is_nan(),
        self.outer_radius.is_nan(),
        self.inner_radius.is_nan(),
        self.start_angle.is_nan(),
        self.sweep_angle.is_nan()
      ),
      (false, false, false, false, false)
    )
  }
}

impl Add<Vec2> for CircleSegment {
  type Output = CircleSegment;

  #[inline]
  fn add(self, v: Vec2) -> Self {
    Self {
      center: self.center + v,
      ..self
    }
  }
}

impl Sub<Vec2> for CircleSegment {
  type Output = CircleSegment;

  #[inline]
  fn sub(self, v: Vec2) -> Self {
    Self {
      center: self.center - v,
      ..self
    }
  }
}

type CircleSegmentPathIter = iter::Chain<
  iter::Chain<
    iter::Chain<iter::Chain<iter::Once<PathEl>, iter::Once<PathEl>>, ArcAppendIter>,
    iter::Once<PathEl>,
  >,
  ArcAppendIter,
>;

impl Shape for CircleSegment {
  type PathElementsIter<'iter> = CircleSegmentPathIter;

  fn path_elements(&self, tolerance: f64) -> CircleSegmentPathIter {
    iter::once(PathEl::MoveTo({
      let Ok(result) = point_on_circle(
        self.center,
        Radius(self.inner_radius),
        Radians(self.start_angle),
      );
      result
    }))
    .chain(iter::once(PathEl::LineTo({
      let Ok(result) = point_on_circle(
        self.center,
        Radius(self.outer_radius),
        Radians(self.start_angle),
      );
      result
    })))
    .chain(self.outer_arc().append_iter(tolerance))
    .chain(iter::once(PathEl::LineTo({
      let Ok(result) = point_on_circle(
        self.center,
        Radius(self.inner_radius),
        Radians(self.start_angle + self.sweep_angle),
      );
      result
    })))
    .chain(self.inner_arc().append_iter(tolerance))
  }

  #[inline]
  fn area(&self) -> f64 {
    0.5 * (self.outer_radius.powi(2) - self.inner_radius.powi(2)).abs() * self.sweep_angle
  }

  #[inline]
  fn perimeter(&self, _accuracy: f64) -> f64 {
    2.0 * (self.outer_radius - self.inner_radius).abs()
      + self.sweep_angle * (self.inner_radius + self.outer_radius)
  }

  fn winding(&self, pt: Point) -> i32 {
    let angle = (pt - self.center).atan2();

    let dist2 = (pt - self.center).hypot2();
    let inner = self.inner_radius.powi(2);
    let outer = self.outer_radius.powi(2);
    let sweep = self.start_angle..=(self.start_angle + self.sweep_angle);

    match (
      sweep.contains(&angle),
      dist2 > inner.min(outer),
      dist2 < inner.max(outer),
    ) {
      (true, true, true) => 1,
      _ => 0,
    }
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    let r = self.inner_radius.max(self.outer_radius);
    let (x, y) = <(f64, f64)>::from(self.center);
    Rect::new(x - r, y - r, x + r, y + r)
  }
}

struct Radius<T>(T);

struct Radians<T>(T);

#[inline]
fn point_on_circle(
  center: Point,
  Radius(radius): Radius<f64>,
  Radians(angle): Radians<f64>,
) -> Result<Point, console_core_never::Never> {
  let (angle_sin, angle_cos) = angle.sin_cos();
  Ok(
    center
      + Vec2 {
        x: angle_cos * radius,
        y: angle_sin * radius,
      },
  )
}

#[cfg(test)]
mod tests {
  use crate::{Circle, Point, Shape};
  use core::f64::consts::PI;

  fn assert_approx_eq(
    AssertApproxEqArguments { x, y }: AssertApproxEqArguments<f64>,
  ) -> Result<(), console_core_never::Never> {
    assert!((x - y).abs() < 1e-7, "{x} != {y}");
    Ok(())
  }

  struct AssertApproxEqArguments<T> {
    x: T,
    y: T,
  }

  #[test]
  fn area_sign() {
    let center = Point::new(5.0, 5.0);
    let c = Circle::new(center, 5.0);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: c.area(),
      y: 25.0 * PI,
    });

    assert_eq!(c.winding(center), 1);

    let p = c.to_path(1e-9);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: c.area(),
      y: p.area(),
    });
    assert_eq!(c.winding(center), p.winding(center));

    let c_neg_radius = Circle::new(center, -5.0);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: c_neg_radius.area(),
      y: 25.0 * PI,
    });

    assert_eq!(c_neg_radius.winding(center), 1);

    let p_neg_radius = c_neg_radius.to_path(1e-9);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: c_neg_radius.area(),
      y: p_neg_radius.area(),
    });
    assert_eq!(c_neg_radius.winding(center), p_neg_radius.winding(center));
  }
}
