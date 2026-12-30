//! Lines.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::ops::{Add, Mul, Range, Sub};

use console_core_fixed_capacity_vectors::FixedVec;
use console_core_geometry::LineSegment;

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

use crate::{
  Affine, MAX_EXTREMA, Nearest, ParamCurve, ParamCurveArclen, ParamCurveArea,
  ParamCurveCurvature, ParamCurveDeriv, ParamCurveExtrema, ParamCurveNearest, PathEl, Point,
  Rect, Shape, Vec2,
};

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Line {
  pub p0: Point,
  pub p1: Point,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Line preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Line preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Line coordinates and curve parameters as f64"
  )
)]
impl Line {
  #[inline(always)]
  #[must_use]
  pub fn new(p0: impl Into<Point>, p1: impl Into<Point>) -> Line {
    Line {
      p0: Into::<crate::Point>::into(p0),
      p1: Into::<crate::Point>::into(p1),
    }
  }

  const fn segment(&self) -> Result<LineSegment<f64>, console_core_never::Never> {
    Ok(LineSegment {
      start: {
        let Ok(result) = self.p0.coordinates();
        result
      },
      end: {
        let Ok(result) = self.p1.coordinates();
        result
      },
    })
  }

  const fn from_segment(segment: LineSegment<f64>) -> Result<Self, console_core_never::Never> {
    Ok(Self {
      p0: {
        let Ok(result) = Point::from_coordinates(segment.start);
        result
      },
      p1: {
        let Ok(result) = Point::from_coordinates(segment.end);
        result
      },
    })
  }

  #[must_use]
  #[inline(always)]
  pub const fn reversed(&self) -> Line {
    let Ok(reversed) = {
      let Ok(result) = self.segment();
      result
    }
    .reversed();

    {
      let Ok(result) = Self::from_segment(reversed);
      result
    }
  }

  #[inline]
  #[must_use]
  pub fn length(self) -> f64 {
    let Ok(length_squared) = {
      let Ok(result) = self.segment();
      result
    }
    .length_squared();
    length_squared.sqrt()
  }

  #[must_use]
  #[inline]
  pub fn midpoint(&self) -> Point {
    let Ok(point) = {
      let Ok(result) = self.segment();
      result
    }
    .midpoint();
    Point::from(point)
  }

  #[must_use]
  pub fn crossing_point(self, other: Line) -> Option<Point> {
    let Ok(other_2) = other.segment();
    let Ok(crossing) = {
      let Ok(result) = self.segment();
      result
    }
    .crossing(other_2);
    let intersection = crossing?;
    let Ok(point) = other_2.point_at(intersection.second_fraction);
    Some(Point::from(point))
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(self) -> bool {
    matches!((self.p0.is_finite(), self.p1.is_finite()), (true, true))
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(self) -> bool {
    !matches!((self.p0.is_nan(), self.p1.is_nan()), (false, false))
  }
}

impl From<Line> for LineSegment<f64> {
  fn from(line: Line) -> Self {
    {
      let Ok(result) = line.segment();
      result
    }
  }
}

impl From<LineSegment<f64>> for Line {
  fn from(segment: LineSegment<f64>) -> Self {
    {
      let Ok(result) = Self::from_segment(segment);
      result
    }
  }
}

impl From<(Point, Point)> for Line {
  #[inline(always)]
  fn from((from, to): (Point, Point)) -> Self {
    Line::new(from, to)
  }
}

impl From<(Point, Vec2)> for Line {
  #[inline(always)]
  fn from((origin, displacement): (Point, Vec2)) -> Self {
    Line::new(origin, origin + displacement)
  }
}

impl ParamCurve for Line {
  #[inline]
  fn eval(&self, t: f64) -> Point {
    let Ok(point) = {
      let Ok(result) = self.segment();
      result
    }
    .point_at(t);
    Point::from(point)
  }

  #[inline]
  fn subsegment(&self, range: Range<f64>) -> Line {
    Line {
      p0: self.eval(range.start),
      p1: self.eval(range.end),
    }
  }

  #[inline(always)]
  fn start(&self) -> Point {
    self.p0
  }

  #[inline(always)]
  fn end(&self) -> Point {
    self.p1
  }
}

impl ParamCurveDeriv for Line {
  type DerivResult = ConstPoint;

  #[inline]
  fn deriv(&self) -> ConstPoint {
    ConstPoint((self.p1 - self.p0).to_point())
  }
}

impl ParamCurveArclen for Line {
  #[inline]
  fn arclen(&self, _accuracy: f64) -> f64 {
    self.length()
  }

  #[inline]
  fn inv_arclen(&self, arclen: f64, _accuracy: f64) -> f64 {
    arclen / self.length()
  }
}

impl ParamCurveArea for Line {
  #[inline]
  fn signed_area(&self) -> f64 {
    self.p0.to_vec2().cross(self.p1.to_vec2()) * 0.5
  }
}

impl ParamCurveNearest for Line {
  #[inline]
  fn nearest(&self, point: Point, _accuracy: f64) -> Nearest {
    let Ok(projection) = {
      let Ok(result) = self.segment();
      result
    }
    .nearest({
      let Ok(result) = point.coordinates();
      result
    });
    Nearest {
      distance_sq: projection.distance_squared,
      t: projection.fraction,
    }
  }
}

impl ParamCurveCurvature for Line {
  #[inline(always)]
  fn curvature(&self, _t: f64) -> f64 {
    0.0
  }
}

impl ParamCurveExtrema for Line {
  #[inline]
  fn extrema(&self) -> FixedVec<f64, MAX_EXTREMA> {
    FixedVec::new()
  }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ConstPoint(Point);

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ConstPoint preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "ConstPoint preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
impl ConstPoint {
  #[inline]
  #[must_use]
  pub const fn is_finite(self) -> bool {
    self.0.is_finite()
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(self) -> bool {
    self.0.is_nan()
  }
}

impl ParamCurve for ConstPoint {
  #[inline(always)]
  fn eval(&self, _t: f64) -> Point {
    self.0
  }

  #[inline(always)]
  fn subsegment(&self, _range: Range<f64>) -> ConstPoint {
    *self
  }
}

impl ParamCurveDeriv for ConstPoint {
  type DerivResult = ConstPoint;

  #[inline(always)]
  fn deriv(&self) -> ConstPoint {
    ConstPoint(Point::new(0.0, 0.0))
  }
}

impl ParamCurveArclen for ConstPoint {
  #[inline(always)]
  fn arclen(&self, _accuracy: f64) -> f64 {
    0.0
  }

  #[inline(always)]
  fn inv_arclen(&self, _arclen: f64, _accuracy: f64) -> f64 {
    0.0
  }
}

impl Mul<Line> for Affine {
  type Output = Line;

  #[inline]
  fn mul(self, other: Line) -> Line {
    Line {
      p0: self * other.p0,
      p1: self * other.p1,
    }
  }
}

impl Add<Vec2> for Line {
  type Output = Line;

  #[inline]
  fn add(self, v: Vec2) -> Line {
    Line::new(self.p0 + v, self.p1 + v)
  }
}

impl Sub<Vec2> for Line {
  type Output = Line;

  #[inline]
  fn sub(self, v: Vec2) -> Line {
    Line::new(self.p0 - v, self.p1 - v)
  }
}

#[doc(hidden)]
pub struct LinePathIter {
  line: Line,
  ix: u8,
}

impl Shape for Line {
  type PathElementsIter<'iter> = LinePathIter;

  #[inline]
  fn path_elements(&self, _tolerance: f64) -> LinePathIter {
    LinePathIter { line: *self, ix: 0 }
  }

  #[inline(always)]
  fn area(&self) -> f64 {
    0.0
  }

  #[inline]
  fn perimeter(&self, _accuracy: f64) -> f64 {
    self.length()
  }

  #[inline(always)]
  fn winding(&self, _pt: Point) -> i32 {
    0
  }

  #[inline(always)]
  fn bounding_box(&self) -> Rect {
    let Ok(bounds) = {
      let Ok(result) = self.segment();
      result
    }
    .bounds();
    Rect::from_bounds(bounds)
  }

  #[inline(always)]
  fn as_line(&self) -> Option<Line> {
    Some(*self)
  }
}

impl Iterator for LinePathIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let next = self.ix.checked_add(1)?;
    self.ix = next;

    match self.ix {
      1 => Some(PathEl::MoveTo(self.line.p0)),
      2 => Some(PathEl::LineTo(self.line.p1)),
      _ => None,
    }
  }
}

#[cfg(test)]
mod tests {
  use crate::{Line, ParamCurveArclen, Point};

  #[test]
  fn line_reversed() {
    let l = Line::new((0.0, 0.0), (1.0, 1.0));
    let f = l.reversed();

    assert_eq!(l.p0, f.p1);
    assert_eq!(l.p1, f.p0);

    assert_eq!(l, f.reversed());
  }

  #[test]
  fn line_arclen() {
    let l = Line::new((0.0, 0.0), (1.0, 1.0));
    let true_len = 2.0f64.sqrt();
    let epsilon = 1e-9;
    assert!(l.arclen(epsilon) - true_len < epsilon);

    let t = l.inv_arclen(true_len / 3.0, epsilon);
    assert!((t - 1.0 / 3.0).abs() < epsilon);
  }

  #[test]
  fn line_midpoint() {
    let l = Line::new((0.0, 0.0), (2.0, 4.0));
    assert_eq!(l.midpoint(), Point::new(1.0, 2.0));
  }

  #[test]
  fn line_is_finite() {
    assert!(
      (Line {
        p0: Point::new(0., 0.),
        p1: Point::new(1., 1.)
      })
      .is_finite()
    );

    assert!(
      !(Line {
        p0: Point::new(0., 0.),
        p1: Point::new(f64::INFINITY, 1.)
      })
      .is_finite()
    );

    assert!(
      !(Line {
        p0: Point::new(0., 0.),
        p1: Point::new(0., f64::INFINITY)
      })
      .is_finite()
    );
  }

  #[test]
  fn line_nearest() {
    use crate::{ParamCurve, ParamCurveNearest};

    const EPSILON: f64 = 1e-9;

    let line = Line::new((-4., 0.), (2., 1.));

    let point = Point::new(4., 0.);
    let nearest = line.nearest(point, 0.);
    assert_eq!(nearest.t, 1.);
    assert!((nearest.distance_sq - line.p1.distance_squared(point)).abs() < EPSILON);

    let before_point = Point::new(0., -50.);
    let before_hit = line.nearest(before_point, 0.);
    assert_eq!(before_hit.t, 0.);
    assert!((before_hit.distance_sq - line.p0.distance_squared(before_point)).abs() < EPSILON);

    let middle_point = Point::new(-1., 0.5);
    let middle_hit = line.nearest(middle_point, 0.);
    assert!(middle_hit.t > 0.);
    assert!(middle_hit.t < 1.);

    assert!(
      (line.eval(middle_hit.t).distance_squared(middle_point) - middle_hit.distance_sq).abs()
        < EPSILON
    );

    assert!(
      line
        .eval(middle_hit.t * 0.95)
        .distance_squared(middle_point)
        > middle_hit.distance_sq
    );
    assert!(
      line
        .eval(middle_hit.t * 1.05)
        .distance_squared(middle_point)
        > middle_hit.distance_sq
    );
  }
}
