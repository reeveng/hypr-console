//! Triangle shape
//!
//! Copyright 2024 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT
use crate::{Circle, PathEl, Point, Rect, Shape, Vec2};

use console_core_geometry::Winding;
use core::cmp::*;
use core::f64::consts::FRAC_PI_4;
use core::ops::{Add, Sub};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Triangle {
  pub a: Point,
  pub b: Point,
  pub c: Point,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Triangle preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Triangle preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Triangle coordinates and curve parameters as f64"
  )
)]
impl Triangle {
  pub const ZERO: Self = Self::from_coords((0., 0.), (0., 0.), (0., 0.));

  pub const EQUILATERAL: Self = Self::from_coords(
    (1.0 / 2.0, 1.732_050_807_568_877_2_f64 / 2.0),
    (0.0, 0.0),
    (1.0, 0.0),
  );

  #[inline(always)]
  #[must_use]
  pub fn new(a: impl Into<Point>, b: impl Into<Point>, c: impl Into<Point>) -> Self {
    Self {
      a: Into::<crate::Point>::into(a),
      b: Into::<crate::Point>::into(b),
      c: Into::<crate::Point>::into(c),
    }
  }

  #[inline(always)]
  #[must_use]
  pub const fn from_coords(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Self {
    Self {
      a: Point::new(a.0, a.1),
      b: Point::new(b.0, b.1),
      c: Point::new(c.0, c.1),
    }
  }

  #[inline]
  #[must_use]
  pub fn centroid(&self) -> Point {
    let Ok(centroid) = console_core_geometry::Triangle::from(*self).centroid();
    Point::from(centroid)
  }

  #[inline]
  #[must_use]
  pub fn offsets(&self) -> [Vec2; 3] {
    let centroid = self.centroid().to_vec2();

    [
      (self.a.to_vec2() - centroid),
      (self.b.to_vec2() - centroid),
      (self.c.to_vec2() - centroid),
    ]
  }

  #[inline]
  #[must_use]
  pub fn area(&self) -> f64 {
    let Ok(area) = console_core_geometry::Triangle::from(*self).signed_area();
    area
  }

  #[doc(alias = "is_empty")]
  #[inline]
  #[must_use]
  pub fn is_zero_area(&self) -> bool {
    matches!(f64::classify(self.area()), core::num::FpCategory::Zero)
  }

  #[doc(alias = "incircle")]
  #[inline]
  #[must_use]
  pub fn inscribed_circle(&self) -> Circle {
    let ab = self.a.distance(self.b);
    let bc = self.b.distance(self.c);
    let ac = self.a.distance(self.c);

    let perimeter_recip = 1. / (ab + bc + ac);
    let incenter =
      (self.a.to_vec2() * bc + self.b.to_vec2() * ac + self.c.to_vec2() * ab) * perimeter_recip;

    Circle::new(incenter.to_point(), 2.0 * self.area() * perimeter_recip)
  }

  #[doc(alias = "circumcircle")]
  #[inline]
  #[must_use]
  pub fn circumscribed_circle(&self) -> Circle {
    let b = self.b - self.a;
    let c = self.c - self.a;
    let b_len2 = b.hypot2();
    let c_len2 = c.hypot2();
    let d_recip = 0.5 / b.cross(c);

    let x = (c.y * b_len2 - b.y * c_len2) * d_recip;
    let y = (b.x * c_len2 - c.x * b_len2) * d_recip;
    let r = (b_len2 * c_len2).sqrt() * (c - b).hypot() * d_recip;

    Circle::new(self.a + Vec2::new(x, y), r)
  }

  #[doc(alias = "offset")]
  #[must_use]
  pub fn inflate(&self, scalar: f64) -> Self {
    let centroid = self.centroid();

    Self::new(
      centroid + (0.0, scalar),
      centroid + scalar * Vec2::from_angle(5.0 * FRAC_PI_4),
      centroid + scalar * Vec2::from_angle(7.0 * FRAC_PI_4),
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (self.a.is_finite(), self.b.is_finite(), self.c.is_finite()),
      (true, true, true)
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!(
      (self.a.is_nan(), self.b.is_nan(), self.c.is_nan()),
      (false, false, false)
    )
  }
}

impl From<Triangle> for console_core_geometry::Triangle<f64> {
  fn from(triangle: Triangle) -> Self {
    Self::from([triangle.a, triangle.b, triangle.c].map(console_core_geometry::Point::from))
  }
}

impl From<console_core_geometry::Triangle<f64>> for Triangle {
  fn from(triangle: console_core_geometry::Triangle<f64>) -> Self {
    let [a, b, c] = triangle.vertices.map(Point::from);
    Self { a, b, c }
  }
}

impl From<(Point, Point, Point)> for Triangle {
  fn from(points: (Point, Point, Point)) -> Triangle {
    Triangle::new(points.0, points.1, points.2)
  }
}

impl Add<Vec2> for Triangle {
  type Output = Triangle;

  #[inline]
  fn add(self, v: Vec2) -> Triangle {
    Triangle::new(self.a + v, self.b + v, self.c + v)
  }
}

impl Sub<Vec2> for Triangle {
  type Output = Triangle;

  #[inline]
  fn sub(self, v: Vec2) -> Triangle {
    Triangle::new(self.a - v, self.b - v, self.c - v)
  }
}

#[doc(hidden)]
pub struct TrianglePathIter(core::array::IntoIter<PathEl, 4>);

impl Shape for Triangle {
  type PathElementsIter<'iter> = TrianglePathIter;

  fn path_elements(&self, _tolerance: f64) -> TrianglePathIter {
    TrianglePathIter(
      [
        PathEl::MoveTo(self.a),
        PathEl::LineTo(self.b),
        PathEl::LineTo(self.c),
        PathEl::ClosePath,
      ]
      .into_iter(),
    )
  }

  #[inline]
  fn area(&self) -> f64 {
    Triangle::area(self)
  }

  #[inline]
  fn perimeter(&self, _accuracy: f64) -> f64 {
    self.a.distance(self.b) + self.b.distance(self.c) + self.c.distance(self.a)
  }

  #[inline]
  fn winding(&self, pt: Point) -> i32 {
    let Ok(winding) = console_core_geometry::Triangle::from(*self)
      .winding(console_core_geometry::Point::from(pt));

    match winding {
      Winding::Positive => 1,
      Winding::Negative => -1,
      Winding::Outside => 0,
    }
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    let Ok(bounds) = console_core_geometry::Triangle::from(*self).bounds();
    Rect::from_bounds(bounds)
  }
}

impl Iterator for TrianglePathIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    self.0.next()
  }
}

#[cfg(test)]
mod tests {
  use crate::{Point, Triangle, Vec2};

  fn assert_approx_eq(
    AssertApproxEqArguments {
      x,
      y,
      max_relative_error,
    }: AssertApproxEqArguments<f64>,
  ) -> Result<(), console_core_never::Never> {
    assert!(
      (x - y).abs() <= f64::max(x.abs(), y.abs()) * max_relative_error,
      "{x} != {y}"
    );
    Ok(())
  }

  struct AssertApproxEqArguments<T> {
    x: T,
    y: T,
    max_relative_error: T,
  }

  fn assert_approx_eq_point(x: Point, y: Point) -> Result<(), console_core_never::Never> {
    let max_relative_error = f64::EPSILON * 100.;
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: x.x,
      y: y.x,
      max_relative_error,
    });
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: x.y,
      y: y.y,
      max_relative_error,
    });
    Ok(())
  }

  #[test]
  fn centroid() {
    let test = Triangle::from_coords((-90.02, 3.5), (7.2, -9.3), (8.0, 9.1)).centroid();
    let expected = Point::new(-24.94, 1.1);

    let Ok(()) = assert_approx_eq_point(test, expected);
  }

  #[test]
  fn offsets() {
    let test = Triangle::from_coords((-20.0, 180.2), (1.2, 0.0), (290.0, 100.0)).offsets();
    let expected = [
      Vec2::new(-110.4, 86.8),
      Vec2::new(-89.2, -93.4),
      Vec2::new(199.6, 6.6),
    ];

    test.iter().zip(expected.iter()).for_each(|(t, e)| {
      let Ok(()) = assert_approx_eq_point(t.to_point(), e.to_point());
    });
  }

  #[test]
  fn area() {
    let test = Triangle::new(
      (12123.423, 2382.7834),
      (7892.729, 238.459),
      (7820.2, 712.23),
    );
    let expected = 1079952.9157407999;

    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: test.area(),
      y: -expected,
      max_relative_error: f64::EPSILON * 100.,
    });

    let reversed = Triangle::new(test.b, test.a, test.c);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: reversed.area(),
      y: expected,
      max_relative_error: f64::EPSILON * 100.,
    });
  }

  #[test]
  fn circumcenter() {
    let test = Triangle::EQUILATERAL.circumscribed_circle().center;
    let expected = Point::new(0.5, 0.28867513459481288);

    let Ok(()) = assert_approx_eq_point(test, expected);
  }

  #[test]
  fn inradius() {
    let test = Triangle::EQUILATERAL.inscribed_circle().radius;
    let expected = 0.28867513459481287;

    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: test,
      y: expected,
      max_relative_error: f64::EPSILON * 100.,
    });
  }

  #[test]
  fn circumradius() {
    let test = Triangle::EQUILATERAL;
    let expected = 0.577_350_269_189_625_7;

    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: test.circumscribed_circle().radius,
      y: expected,
      max_relative_error: f64::EPSILON * 100.,
    });

    let reversed = Triangle::new(test.b, test.a, test.c);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: reversed.circumscribed_circle().radius,
      y: -expected,
      max_relative_error: f64::EPSILON * 100.,
    });
  }

  #[test]
  fn inscribed_circle() {
    let test = Triangle::new((-4., 1.), (-4., -1.), (10., 3.));

    let inscribed = test.inscribed_circle();
    let Ok(()) = assert_approx_eq_point(
      inscribed.center,
      crate::Point::from((-3.088_017_852_926_367, 0.20904207741504303)),
    );
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: inscribed.radius,
      y: 0.911_982_147_073_632_9,
      max_relative_error: f64::EPSILON * 100.,
    });
  }

  #[test]
  fn circumscribed_circle() {
    let test = Triangle::new((-4., 1.), (-4., -1.), (10., 3.));

    let circumscribed = test.circumscribed_circle();
    let Ok(()) = assert_approx_eq_point(
      circumscribed.center,
      crate::Point::from((3.2857142857142857, 0.)),
    );
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: circumscribed.radius,
      y: 7.354_021_529_276_428,
      max_relative_error: f64::EPSILON * 100.,
    });
  }
}
