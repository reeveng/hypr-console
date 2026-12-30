//! Quadratic Bézier segments.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::cmp::Ordering::{Equal, Greater, Less};
use core::ops::{Mul, Range};

use console_core_curve_geometry::bezier::Parameter;
use console_core_fixed_capacity_vectors::FixedVec;

use crate::MAX_EXTREMA;
use crate::common::{solve_cubic, solve_quadratic};
use crate::{
  Affine, CubicBez, Line, Nearest, ParamCurve, ParamCurveArclen, ParamCurveArea,
  ParamCurveCurvature, ParamCurveDeriv, ParamCurveExtrema, ParamCurveNearest, PathEl, Point,
  Rect, Shape,
};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct QuadBez {
  pub p0: Point,
  pub p1: Point,
  pub p2: Point,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "QuadBez preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "QuadBez preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply QuadBez coordinates and curve parameters as f64"
  )
)]
impl QuadBez {
  #[inline]
  #[must_use]
  pub fn new<V: Into<Point>>(p0: V, p1: V, p2: V) -> QuadBez {
    QuadBez {
      p0: Into::<crate::Point>::into(p0),
      p1: Into::<crate::Point>::into(p1),
      p2: Into::<crate::Point>::into(p2),
    }
  }

  #[inline]
  #[must_use]
  pub fn raise(&self) -> CubicBez {
    CubicBez::new(
      self.p0,
      self.p0 + (2.0 / 3.0) * (self.p1 - self.p0),
      self.p2 + (2.0 / 3.0) * (self.p1 - self.p2),
      self.p2,
    )
  }

  pub(crate) fn estimate_subdiv(
    &self,
    sqrt_tol: f64,
  ) -> Result<FlattenParams<f64>, console_core_never::Never> {
    let d01 = self.p1 - self.p0;
    let d12 = self.p2 - self.p1;
    let dd = d01 - d12;
    let cross = (self.p2 - self.p0).cross(dd);
    let x0 = d01.dot(dd) * cross.recip();
    let x2 = d12.dot(dd) * cross.recip();
    let scale = (cross / (dd.hypot() * (x2 - x0))).abs();

    let Ok(a0) = approx_parabola_integral(Parameter(x0));
    let Ok(a2) = approx_parabola_integral(Parameter(x2));
    let val = match crate::decision::Precision::from(scale.is_finite()) {
      crate::decision::Precision::Finite => {
        let da = (a2 - a0).abs();
        let sqrt_scale = scale.sqrt();

        match crate::decision::Equality::from(matches!(
          x0.signum().partial_cmp(&x2.signum()),
          Some(Equal)
        )) {
          crate::decision::Equality::Equal => da * sqrt_scale,
          crate::decision::Equality::Unequal => {
            let xmin = sqrt_tol / sqrt_scale;
            sqrt_tol * da / {
              let Ok(result) = approx_parabola_integral(Parameter(xmin));
              result
            }
          }
        }
      }
      crate::decision::Precision::NonFinite => 0.0,
    };
    let Ok(u0) = approx_parabola_inv_integral(Parameter(a0));
    let Ok(u2) = approx_parabola_inv_integral(Parameter(a2));
    let uscale = (u2 - u0).recip();
    Ok(FlattenParams {
      a0,
      a2,
      u0,
      uscale,
      val,
    })
  }

  pub(crate) fn determine_subdiv_t(
    &self,
    params: &FlattenParams<f64>,
    x: f64,
  ) -> Result<f64, console_core_never::Never> {
    let a = params.a0 + (params.a2 - params.a0) * x;
    let Ok(u) = approx_parabola_inv_integral(Parameter(a));
    Ok((u - params.u0) * params.uscale)
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (
        self.p0.is_finite(),
        self.p1.is_finite(),
        self.p2.is_finite()
      ),
      (true, true, true)
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!(
      (self.p0.is_nan(), self.p1.is_nan(), self.p2.is_nan()),
      (false, false, false)
    )
  }

  pub(crate) fn solve_monotonic_for_y(&self, y: f64) -> Result<f64, console_core_never::Never> {
    let start = self.start();
    let end = self.end();

    match (
      y.partial_cmp(&start.y.min(end.y)),
      y.partial_cmp(&start.y.max(end.y)),
    ) {
      (Some(Less), _) | (_, Some(Greater)) => {
        return Ok(f64::from(u8::from((end.y - y).abs() < (start.y - y).abs())));
      }
      _ => {}
    }

    let a = end.y - 2.0 * self.p1.y + start.y;
    let b = 2.0 * (self.p1.y - start.y);
    let c = start.y - y;

    let roots = solve_quadratic(c, b, a);

    match roots.into_iter().find(|t| (0.0..=1.0).contains(t)) {
      Some(t) => Ok(t),
      None => Ok(f64::from(u8::from((end.y - y).abs() < (start.y - y).abs()))),
    }
  }
}

pub struct QuadBezIter {
  quad: QuadBez,
  ix: u8,
}

impl Shape for QuadBez {
  type PathElementsIter<'iter> = QuadBezIter;

  #[inline]
  fn path_elements(&self, _tolerance: f64) -> QuadBezIter {
    QuadBezIter { quad: *self, ix: 0 }
  }

  fn area(&self) -> f64 {
    0.0
  }

  #[inline]
  fn perimeter(&self, accuracy: f64) -> f64 {
    self.arclen(accuracy)
  }

  fn winding(&self, _pt: Point) -> i32 {
    0
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    ParamCurveExtrema::bounding_box(self)
  }
}

impl Iterator for QuadBezIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let next = self.ix.checked_add(1)?;
    self.ix = next;

    match self.ix {
      1 => Some(PathEl::MoveTo(self.quad.p0)),
      2 => Some(PathEl::QuadTo(self.quad.p1, self.quad.p2)),
      _ => None,
    }
  }
}

pub(crate) struct FlattenParams<T> {
  a0: T,
  a2: T,
  u0: T,
  uscale: T,
  pub(crate) val: T,
}

fn approx_parabola_integral(
  Parameter(x): Parameter<f64>,
) -> Result<f64, console_core_never::Never> {
  const D: f64 = 0.67;
  Ok(x / (1.0 - D + (D.powi(4) + 0.25 * x * x).sqrt().sqrt()))
}

fn approx_parabola_inv_integral(
  Parameter(x): Parameter<f64>,
) -> Result<f64, console_core_never::Never> {
  const B: f64 = 0.39;
  Ok(x * (1.0 - B + (B * B + 0.25 * x * x).sqrt()))
}

impl ParamCurve for QuadBez {
  #[inline]
  fn eval(&self, t: f64) -> Point {
    let mt = 1.0 - t;
    (self.p0.to_vec2() * (mt * mt) + (self.p1.to_vec2() * (mt * 2.0) + self.p2.to_vec2() * t) * t)
      .to_point()
  }

  fn subsegment(&self, range: Range<f64>) -> QuadBez {
    let (t0, t1) = (range.start, range.end);
    let p0 = self.eval(t0);
    let p2 = self.eval(t1);
    let p1 = p0 + (self.p1 - self.p0).lerp(self.p2 - self.p1, t0) * (t1 - t0);
    QuadBez { p0, p1, p2 }
  }

  #[inline]
  fn subdivide(&self) -> (QuadBez, QuadBez) {
    let pm = self.eval(0.5);
    (
      QuadBez::new(self.p0, self.p0.midpoint(self.p1), pm),
      QuadBez::new(pm, self.p1.midpoint(self.p2), self.p2),
    )
  }

  #[inline]
  fn start(&self) -> Point {
    self.p0
  }

  #[inline]
  fn end(&self) -> Point {
    self.p2
  }
}

impl ParamCurveDeriv for QuadBez {
  type DerivResult = Line;

  #[inline]
  fn deriv(&self) -> Line {
    Line::new(
      (2.0 * (self.p1.to_vec2() - self.p0.to_vec2())).to_point(),
      (2.0 * (self.p2.to_vec2() - self.p1.to_vec2())).to_point(),
    )
  }
}

impl ParamCurveArclen for QuadBez {
  fn arclen(&self, _accuracy: f64) -> f64 {
    let d2 = self.p0.to_vec2() - 2.0 * self.p1.to_vec2() + self.p2.to_vec2();
    let a = d2.hypot2();
    let d1 = self.p1 - self.p0;
    let c = d1.hypot2();

    match (a).partial_cmp(&(5e-4 * c)) {
      Some(Less) => {
        let v0 = (-0.492943519233745 * self.p0.to_vec2()
          + 0.430331482911935 * self.p1.to_vec2()
          + 0.0626120363218102 * self.p2.to_vec2())
        .hypot();
        let v1 = ((self.p2 - self.p0) * 0.4444444444444444).hypot();
        let v2 = (-0.0626120363218102 * self.p0.to_vec2()
          - 0.430331482911935 * self.p1.to_vec2()
          + 0.492943519233745 * self.p2.to_vec2())
        .hypot();
        return v0 + v1 + v2;
      }
      Some(Equal | Greater) | None => {}
    }

    let b = 2.0 * d2.dot(d1);

    let sabc = (a + b + c).sqrt();
    let a2 = a.powf(-0.5);
    let a32 = a2.powi(3);
    let c2 = 2.0 * c.sqrt();
    let ba_c2 = b * a2 + c2;

    let v0 = 0.25 * a2 * a2 * b * (2.0 * sabc - c2) + sabc;

    match (ba_c2 * a2).partial_cmp(&(1e-13)) {
      Some(Less) => v0,
      Some(Equal | Greater) | None => {
        v0 + 0.25 * a32 * (4.0 * c * a - b * b) * (((2.0 * a + b) * a2 + 2.0 * sabc) / ba_c2).ln()
      }
    }
  }
}

impl ParamCurveArea for QuadBez {
  #[inline]
  fn signed_area(&self) -> f64 {
    (self.p0.x * (2.0 * self.p1.y + self.p2.y) + 2.0 * self.p1.x * (self.p2.y - self.p0.y)
      - self.p2.x * (self.p0.y + 2.0 * self.p1.y))
      * (1.0 / 6.0)
  }
}

impl ParamCurveNearest for QuadBez {
  fn nearest(&self, p: Point, _accuracy: f64) -> Nearest {
    let d0 = self.p1 - self.p0;
    let d1 = self.p0.to_vec2() + self.p2.to_vec2() - 2.0 * self.p1.to_vec2();
    let d = self.p0 - p;
    let c0 = d.dot(d0);
    let c1 = 2.0 * d0.hypot2() + d.dot(d1);
    let c2 = 3.0 * d1.dot(d0);
    let c3 = d1.hypot2();
    let roots = solve_cubic(c0, c1, c2, c3);
    let Ok(nearest) = Nearest::on_curve(self, p, roots.iter().copied());
    nearest
  }
}

impl ParamCurveCurvature for QuadBez {}

impl ParamCurveExtrema for QuadBez {
  fn extrema(&self) -> FixedVec<f64, MAX_EXTREMA> {
    let mut result = FixedVec::new();
    let d0 = self.p1 - self.p0;
    let d1 = self.p2 - self.p1;
    let dd = d1 - d0;

    for (delta, change) in [(d0.x, dd.x), (d0.y, dd.y)] {
      let t = -delta / change;

      match (t > 0.0, t < 1.0) {
        (true, true) => result.push(t),
        (false, _) | (_, false) => {}
      }
    }

    result.sort_by(f64::total_cmp);
    result
  }
}

impl Mul<QuadBez> for Affine {
  type Output = QuadBez;

  #[inline]
  fn mul(self, other: QuadBez) -> QuadBez {
    QuadBez {
      p0: self * other.p0,
      p1: self * other.p1,
      p2: self * other.p2,
    }
  }
}

#[cfg(test)]
mod tests {
  use crate::{
    Affine, Nearest, ParamCurve, ParamCurveArclen, ParamCurveArea, ParamCurveDeriv,
    ParamCurveExtrema, ParamCurveNearest, Point, QuadBez,
  };
  use console_core_curve_geometry::bezier::Parameter;
  use console_core_curve_geometry::integration::Accuracy;

  fn assert_near(
    p0: Point,
    p1: Point,
    Accuracy(epsilon): Accuracy<f64>,
  ) -> Result<(), console_core_never::Never> {
    assert!((p1 - p0).hypot() < epsilon, "{p0:?} != {p1:?}");
    Ok(())
  }

  #[test]
  fn quadbez_deriv() {
    let q = QuadBez::new((0.0, 0.0), (0.0, 0.5), (1.0, 1.0));
    let deriv = q.deriv();

    let n = 10;

    for i in 0..=n {
      let t = f64::from(i) * f64::from(n).recip();
      let delta = 1e-6;
      let p = q.eval(t);
      let p1 = q.eval(t + delta);
      let d_approx = (p1 - p) * delta.recip();
      let d = deriv.eval(t).to_vec2();
      assert!((d - d_approx).hypot() < delta * 2.0);
    }
  }

  #[test]
  fn quadbez_arclen() {
    let q = QuadBez::new((0.0, 0.0), (0.0, 0.5), (1.0, 1.0));
    let true_arclen = 0.5 * 5.0f64.sqrt() + 0.25 * (2.0 + 5.0f64.sqrt()).ln();

    for i in 0..12 {
      let accuracy = 0.1f64.powi(i);
      let est = q.arclen(accuracy);
      let error = est - true_arclen;
      assert!(error.abs() < accuracy, "{est} != {true_arclen}");
    }
  }

  #[test]
  fn quadbez_arclen_pathological() {
    let q = QuadBez::new((-1.0, 0.0), (1.03, 0.0), (1.0, 0.0));
    let true_arclen = 2.0008737864167325;
    let accuracy = 1e-11;
    let est = q.arclen(accuracy);
    assert!(
      (est - true_arclen).abs() < accuracy,
      "{est} != {true_arclen}"
    );
  }

  #[test]
  fn quadbez_subsegment() {
    let q = QuadBez::new((3.1, 4.1), (5.9, 2.6), (5.3, 5.8));
    let t0 = 0.1;
    let t1 = 0.8;
    let qs = q.subsegment(t0..t1);
    let epsilon = 1e-12;
    let n = 10;

    for i in 0..=n {
      let t = f64::from(i) * f64::from(n).recip();
      let ts = t0 + t * (t1 - t0);
      let Ok(()) = assert_near(q.eval(ts), qs.eval(t), Accuracy(epsilon));
    }
  }

  #[test]
  fn quadbez_raise() {
    let q = QuadBez::new((3.1, 4.1), (5.9, 2.6), (5.3, 5.8));
    let c = q.raise();
    let qd = q.deriv();
    let cd = c.deriv();
    let epsilon = 1e-12;
    let n = 10;

    for i in 0..=n {
      let t = f64::from(i) * f64::from(n).recip();
      let Ok(()) = assert_near(q.eval(t), c.eval(t), Accuracy(epsilon));
      let Ok(()) = assert_near(qd.eval(t), cd.eval(t), Accuracy(epsilon));
    }
  }

  #[test]
  fn quadbez_signed_area() {
    let q = QuadBez::new((1.0, 0.0), (0.5, 1.0), (0.0, 1.0));
    let epsilon = 1e-12;
    assert!((q.signed_area() - 2.0 / 3.0).abs() < epsilon);
    assert!(((Affine::rotate(0.5) * q).signed_area() - 2.0 / 3.0).abs() < epsilon);
    assert!(((Affine::translate((0.0, 1.0)) * q).signed_area() - 3.5 / 3.0).abs() < epsilon);
    assert!(((Affine::translate((1.0, 0.0)) * q).signed_area() - 3.5 / 3.0).abs() < epsilon);
  }

  fn verify(
    result: Nearest,
    Parameter(expected): Parameter<f64>,
  ) -> Result<(), console_core_never::Never> {
    assert!(
      (result.t - expected).abs() < 1e-6,
      "got {result:?} expected {expected}"
    );
    Ok(())
  }

  #[test]
  fn quadbez_nearest() {
    let q = QuadBez::new((-1.0, 1.0), (0.0, -1.0), (1.0, 1.0));
    let Ok(()) = verify(
      q.nearest(crate::Point::from((0.0, 0.0)), 1e-3),
      Parameter(0.5),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((0.0, 0.1)), 1e-3),
      Parameter(0.5),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((0.0, -0.1)), 1e-3),
      Parameter(0.5),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((0.5, 0.25)), 1e-3),
      Parameter(0.75),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((1.0, 1.0)), 1e-3),
      Parameter(1.0),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((1.1, 1.1)), 1e-3),
      Parameter(1.0),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((-1.1, 1.1)), 1e-3),
      Parameter(0.0),
    );
    let a = Affine::rotate(0.5);
    let Ok(()) = verify(
      (a * q).nearest(a * Point::new(0.5, 0.25), 1e-3),
      Parameter(0.75),
    );
  }

  #[test]
  fn quadbez_nearest_low_order() {
    let q = QuadBez::new((-1.0, 0.0), (0.0, 0.0), (1.0, 0.0));

    let Ok(()) = verify(
      q.nearest(crate::Point::from((0.0, 0.0)), 1e-3),
      Parameter(0.5),
    );
    let Ok(()) = verify(
      q.nearest(crate::Point::from((0.0, 1.0)), 1e-3),
      Parameter(0.5),
    );
  }

  #[test]
  fn quadbez_nearest_rounding_panic() {
    let quad = QuadBez::new(
      (-1.0394736842105263, 0.0),
      (0.8210526315789474, -1.511111111111111),
      (0.0, 1.9333333333333333),
    );
    let test = Point::new(-1.7976931348623157e308, 0.8571428571428571);

    let _res = quad.nearest(test, 1e-6);
  }

  #[test]
  fn quadbez_extrema() {
    let q = QuadBez::new((-1.0, 1.0), (0.0, -1.0), (1.0, 1.0));
    let extrema = q.extrema();
    assert_eq!(extrema.len(), 1);
    assert!(matches!(extrema.as_slice(), [t] if (t-0.5).abs()<1e-6));

    let q_2 = QuadBez::new((0.0, 0.5), (1.0, 1.0), (0.5, 0.0));
    let forward = q_2.extrema();
    assert_eq!(forward.len(), 2);
    assert!(matches!(forward.as_slice(), [a, _] if (a-1.0/3.0).abs()<1e-6));
    assert!(matches!(forward.as_slice(), [_, b] if (b-2.0/3.0).abs()<1e-6));

    let q_3 = QuadBez::new((0.5, 0.0), (1.0, 1.0), (0.0, 0.5));
    let reverse = q_3.extrema();
    assert_eq!(reverse.len(), 2);
    assert!(matches!(reverse.as_slice(), [a, _] if (a-1.0/3.0).abs()<1e-6));
    assert!(matches!(reverse.as_slice(), [_, b] if (b-2.0/3.0).abs()<1e-6));
  }

  #[test]
  fn perimeter_not_nan() {
    let q = QuadBez::new((2685., -1251.), (2253., -1303.), (2253., -1303.));

    let len = q.arclen(crate::DEFAULT_ACCURACY);
    assert!(len.is_finite());
  }
}
