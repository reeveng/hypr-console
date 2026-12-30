//! An ellipse arc.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Affine, Ellipse, ParamCurve, PathEl, Point, Rect, Shape, Vec2};

use core::{
  f64::consts::{FRAC_PI_2, PI},
  iter,
  ops::{Mul, Range},
};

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
    reason = "Kurbo clients supply Arc coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Arc {
  pub center: Point,
  pub radii: Vec2,
  pub start_angle: f64,
  pub sweep_angle: f64,
  pub x_rotation: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Arc preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Arc with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Arc coordinates and curve parameters as f64"
  )
)]
impl Arc {
  #[inline(always)]
  #[must_use]
  pub fn new(
    center: impl Into<Point>,
    radii: impl Into<Vec2>,
    start_angle: f64,
    sweep_angle: f64,
    x_rotation: f64,
  ) -> Self {
    Self {
      center: Into::<crate::Point>::into(center),
      radii: Into::<crate::Vec2>::into(radii),
      start_angle,
      sweep_angle,
      x_rotation,
    }
  }

  #[must_use]
  #[inline]
  pub fn reversed(&self) -> Arc {
    Self {
      center: self.center,
      radii: self.radii,
      start_angle: self.start_angle + self.sweep_angle,
      sweep_angle: -self.sweep_angle,
      x_rotation: self.x_rotation,
    }
  }

  #[inline]
  fn angle_at(&self, t: f64) -> Result<f64, console_core_never::Never> {
    Ok(self.start_angle + self.sweep_angle * t)
  }

  #[must_use]
  pub fn append_iter(&self, tolerance: f64) -> ArcAppendIter {
    let sign = self.sweep_angle.signum();
    let scaled_err = self.radii.x.max(self.radii.y) / tolerance;

    let n_err = (1.1163 * scaled_err).powf(1.0 / 6.0).max(3.999_999);
    let n = (n_err * self.sweep_angle.abs() * (1.0 / (2.0 * PI))).ceil();
    let angle_step = self.sweep_angle / n;
    let Ok(remaining) = console_core_number_conversion::toward_zero_u32(n);
    let arm_len = (4.0 / 3.0) * (0.25 * angle_step).abs().tan() * sign;
    let Ok(p0) = sample_ellipse(self, Radians(self.start_angle));

    ArcAppendIter {
      remaining,
      arc: Arc {
        sweep_angle: angle_step,
        ..*self
      },
      arm: ArmLength(arm_len),
      p0,
    }
  }

  pub fn to_cubic_beziers<P>(self, tolerance: f64, mut p: P)
  where
    P: FnMut(Point, Point, Point),
  {
    for element in self.append_iter(tolerance) {
      match element {
        PathEl::CurveTo(a, b, end) => p(a, b, end),
        PathEl::MoveTo(_) | PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::ClosePath => break,
      }
    }
  }
}

struct ArmLength<T>(T);

#[doc(hidden)]
pub struct ArcAppendIter {
  remaining: u32,
  arc: Arc,
  arm: ArmLength<f64>,
  p0: Vec2,
}

impl Iterator for ArcAppendIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<Self::Item> {
    let next = self.remaining.checked_sub(1)?;
    self.remaining = next;
    let angle = self.arc.start_angle + self.arc.sweep_angle;
    let Ok(first) = sample_ellipse(&self.arc, Radians(self.arc.start_angle + FRAC_PI_2));
    let Ok(last) = sample_ellipse(&self.arc, Radians(angle + FRAC_PI_2));
    let Ok(end) = sample_ellipse(&self.arc, Radians(angle));
    let p1 = self.p0 + self.arm.0 * first;
    let p2 = end - self.arm.0 * last;
    self.arc.start_angle = angle;
    self.p0 = end;
    let center = self.arc.center;
    Some(PathEl::CurveTo(center + p1, center + p2, center + end))
  }
}

fn sample_ellipse(
  arc: &Arc,
  Radians(angle): Radians<f64>,
) -> Result<Vec2, console_core_never::Never> {
  let (sin, cos) = angle.sin_cos();
  let x = arc.radii.x * cos;
  let y = arc.radii.y * sin;
  let (s, c) = arc.x_rotation.sin_cos();
  Ok(Vec2::new(x * c - y * s, x * s + y * c))
}

struct Radians<T>(T);

impl ParamCurve for Arc {
  fn eval(&self, t: f64) -> Point {
    self.center + {
      let Ok(value) = sample_ellipse(
        self,
        Radians({
          let Ok(result) = self.angle_at(t);
          result
        }),
      );
      value
    }
  }

  fn subsegment(&self, range: Range<f64>) -> Self {
    Self {
      center: self.center,
      radii: self.radii,
      start_angle: {
        let Ok(result) = self.angle_at(range.start);
        result
      },
      sweep_angle: self.sweep_angle * (range.end - range.start),
      x_rotation: self.x_rotation,
    }
  }
}

impl Shape for Arc {
  type PathElementsIter<'iter> = iter::Chain<iter::Once<PathEl>, ArcAppendIter>;

  fn path_elements(&self, tolerance: f64) -> Self::PathElementsIter<'_> {
    iter::once(PathEl::MoveTo(self.start())).chain(self.append_iter(tolerance))
  }

  #[inline]
  fn area(&self) -> f64 {
    let Vec2 { x, y } = self.radii;
    PI * x * y
  }

  #[inline]
  fn perimeter(&self, accuracy: f64) -> f64 {
    let Ok(result) = self
      .path_segments(0.1)
      .perimeter(console_core_curve_geometry::integration::Accuracy(accuracy));
    result
  }

  #[inline]
  fn winding(&self, pt: Point) -> i32 {
    let Ok(result) = self.path_segments(0.1).winding(pt);
    result
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    let Ok(result) = self.path_segments(0.1).bounding_box();
    result
  }
}

impl Mul<Arc> for Affine {
  type Output = Arc;

  fn mul(self, arc: Arc) -> Self::Output {
    let ellipse = self * Ellipse::new(arc.center, arc.radii, arc.x_rotation);
    let center = ellipse.center();
    let (radii, rotation) = ellipse.radii_and_rotation();
    Arc {
      center,
      radii,
      x_rotation: rotation,
      start_angle: arc.start_angle,
      sweep_angle: arc.sweep_angle,
    }
  }
}

#[cfg(test)]
mod tests {
  use core::f64::consts::{FRAC_PI_4, FRAC_PI_6};

  use crate::ParamCurve;

  use super::*;

  fn assert_point_near(actual: Point, expected: Point) -> Result<(), console_core_never::Never> {
    let epsilon = 1e-12;
    assert!(
      actual.distance(expected) <= epsilon,
      "expected {expected:?}, got {actual:?}"
    );
    Ok(())
  }

  fn assert_subsegment_matches(
    arc: Arc,
    range: Range<f64>,
  ) -> Result<(), console_core_never::Never> {
    let subsegment = arc.subsegment(range.clone());

    for t in [0.0, 0.25, 0.5, 1.0] {
      let expected_t = range.start + (range.end - range.start) * t;
      let Ok(()) = assert_point_near(subsegment.eval(t), arc.eval(expected_t));
    }

    let Ok(()) = assert_point_near(subsegment.start(), arc.eval(range.start));
    let Ok(()) = assert_point_near(subsegment.end(), arc.eval(range.end));
    Ok(())
  }

  #[test]
  fn reversed_arc() {
    let a = Arc::new((0., 0.), (1., 0.), 0., PI, 0.);
    let f = a.reversed();

    assert_eq!(a.center, f.center);
    assert_eq!(a.radii, f.radii);
    assert_eq!(a.x_rotation, f.x_rotation);

    assert_eq!(a.sweep_angle, -f.sweep_angle);

    assert_eq!(a, f.reversed());
  }

  #[test]
  fn eval_endpoints_and_midpoint() {
    let arc = Arc::new((3.0, -2.0), (4.0, 1.5), FRAC_PI_6, PI, 0.0);
    let Ok(()) = assert_point_near(arc.eval(0.0), arc.start());
    let Ok(()) = assert_point_near(arc.eval(1.0), arc.end());
    let Ok(()) = assert_point_near(
      arc.eval(0.5),
      arc.center + {
        let Ok(value) = sample_ellipse(
          &arc,
          Radians({
            let Ok(result) = arc.angle_at(0.5);
            result
          }),
        );
        value
      },
    );
  }

  #[test]
  fn eval_rotated_ellipse() {
    let arc = Arc::new((5.0, 7.0), (3.0, 2.0), FRAC_PI_6, PI / 3.0, FRAC_PI_4);
    let Ok(()) = assert_point_near(
      arc.start(),
      arc.center + {
        let Ok(result) = sample_ellipse(&arc, Radians(arc.start_angle));
        result
      },
    );
    let Ok(()) = assert_point_near(
      arc.end(),
      arc.center + {
        let Ok(value) = sample_ellipse(&arc, Radians(arc.start_angle + arc.sweep_angle));
        value
      },
    );
  }

  #[test]
  fn eval_reversed_arc() {
    let arc = Arc::new((2.0, 3.0), (4.0, 1.0), FRAC_PI_6, PI / 2.0, FRAC_PI_4);
    let reversed = arc.reversed();
    let Ok(()) = assert_point_near(reversed.start(), arc.end());
    let Ok(()) = assert_point_near(reversed.end(), arc.start());
    let Ok(()) = assert_point_near(reversed.eval(0.5), arc.eval(0.5));
  }

  #[test]
  fn subsegment_matches_original() {
    let arc = Arc::new((1.0, -4.0), (3.0, 2.0), -FRAC_PI_4, PI, FRAC_PI_6);
    let Ok(()) = assert_subsegment_matches(arc, 0.2..0.7);
  }

  #[test]
  fn subsegment_negative_sweep_matches_original() {
    let arc = Arc::new((1.0, 2.0), (5.0, 3.0), PI, -0.75 * PI, FRAC_PI_6);
    let Ok(()) = assert_subsegment_matches(arc, 0.1..0.8);
  }

  #[test]
  fn subsegment_tiny_sweep_matches_original() {
    let arc = Arc::new((0.0, 0.0), (2.0, 1.0), 1.0, 1e-9, FRAC_PI_4);
    let Ok(()) = assert_subsegment_matches(arc, 0.25..0.75);
  }
}
