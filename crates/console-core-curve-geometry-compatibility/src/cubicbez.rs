//! Cubic Bézier segments.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::vec;
use alloc::vec::Vec;
use console_core_iteration::reject::*;
use core::cmp::Ordering::{Equal, Greater, Less};
use core::ops::{Mul, Range};

use crate::MAX_EXTREMA;
use crate::decision::Location;
use crate::{Line, QuadSpline, Vec2};
use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_fixed_capacity_vectors::FixedVec;
use console_core_never::Never;

use crate::common::{
  GAUSS_LEGENDRE_COEFFS_8, GAUSS_LEGENDRE_COEFFS_8_HALF, GAUSS_LEGENDRE_COEFFS_16_HALF,
  GAUSS_LEGENDRE_COEFFS_24_HALF, solve_cubic, solve_quadratic, solve_quartic,
};
use crate::{
  Affine, Nearest, ParamCurve, ParamCurveArclen, ParamCurveArea, ParamCurveCurvature,
  ParamCurveDeriv, ParamCurveExtrema, ParamCurveNearest, PathEl, Point, QuadBez, Rect, Shape,
};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

const MAX_SPLINE_SPLIT: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CubicBez {
  pub p0: Point,
  pub p1: Point,
  pub p2: Point,
  pub p3: Point,
}

struct ToQuads {
  c: CubicBez,
  i: u32,
  n: u32,
}

enum DistanceCheck {
  Inside,
  Outside,
  Split,
}

#[derive(Debug)]
pub enum CuspType {
  Loop,
  DoubleInflection,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "CubicBez preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "CubicBez preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply CubicBez coordinates and curve parameters as f64"
  )
)]
impl CubicBez {
  #[inline(always)]
  #[must_use]
  pub fn new<P: Into<Point>>(p0: P, p1: P, p2: P, p3: P) -> CubicBez {
    CubicBez {
      p0: Into::<crate::Point>::into(p0),
      p1: Into::<crate::Point>::into(p1),
      p2: Into::<crate::Point>::into(p2),
      p3: Into::<crate::Point>::into(p3),
    }
  }

  #[inline]
  #[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
  pub fn to_quads(&self, accuracy: f64) -> impl Iterator<Item = (f64, f64, QuadBez)> {
    let max_hypot2 = 432.0 * accuracy * accuracy;
    let p1x2 = 3.0 * self.p1.to_vec2() - self.p0.to_vec2();
    let p2x2 = 3.0 * self.p2.to_vec2() - self.p3.to_vec2();
    let err = (p2x2 - p1x2).hypot2();
    let n = match ::console_core_number_conversion::toward_zero_u32(
      (err / max_hypot2).powf(1. / 6.0).ceil(),
    ) {
      Ok(_converted_number) => _converted_number,
    }
    .max(1);

    ToQuads { c: *self, n, i: 0 }
  }

  #[must_use]
  pub fn approx_spline(&self, accuracy: f64) -> Option<QuadSpline> {
    (1..=MAX_SPLINE_SPLIT).find_map(|n| {
      let Ok(result) = self.approx_spline_n(n, accuracy);
      result
    })
  }

  fn approx_spline_n(
    &self,
    n: u32,
    accuracy: f64,
  ) -> Result<Option<QuadSpline>, console_core_never::Never> {
    match n {
      1 => {
        return Ok(
          {
            let Ok(result) = self.try_approx_quadratic(accuracy);
            result
          }
          .map(|quad| QuadSpline::new(vec![quad.p0, quad.p1, quad.p2])),
        );
      }
      _ => {}
    }

    self.spline_from_pieces(n, Accuracy(accuracy))
  }

  fn spline_from_pieces(
    &self,
    n: u32,
    Accuracy(accuracy): Accuracy<f64>,
  ) -> Result<Option<QuadSpline>, Never> {
    let Ok(cubics) = self.split_into_n(n);
    let mut pieces = (0..n)
      .zip(cubics)
      .map(|(i, curve)| {
        let Ok(control) = curve.approx_quad_control(f64::from(i) / f64::from(n.wrapping_sub(1)));
        (curve, control)
      })
      .peekable();
    let mut spline = vec![self.p0];
    let mut start = self.p0;
    let mut error = Vec2::ZERO;

    for _ in 0..n {
      let (curve, control) = match pieces.next() {
        Some(piece) => piece,
        None => return Ok(None),
      };
      let end = pieces
        .peek()
        .map_or(curve.p3, |(_, next)| control.midpoint(*next));
      let Ok(fit) =
        curve.check_quad(QuadBez::new(start, control, end), error, Accuracy(accuracy));

      match fit {
        Some(delta) => error = delta,
        None => return Ok(None),
      }

      spline.push(control);
      start = end;
    }

    spline.push(self.p3);
    Ok(Some(QuadSpline::new(spline)))
  }

  fn check_quad(
    &self,
    quad: QuadBez,
    previous: Vec2,
    Accuracy(limit): Accuracy<f64>,
  ) -> Result<Option<Vec2>, Never> {
    let delta = quad.p2 - self.p3;

    match delta.hypot().partial_cmp(&limit) {
      Some(Greater) => return Ok(None),
      Some(Less | Equal) | None => {}
    }

    let difference = CubicBez::new(
      previous.to_point(),
      quad.p0.lerp(quad.p1, 2.0 / 3.0) - self.p1.to_vec2(),
      quad.p2.lerp(quad.p1, 2.0 / 3.0) - self.p2.to_vec2(),
      delta.to_point(),
    );
    let Ok(fit) = difference.fit_inside(limit);

    match fit {
      Location::Inside => Ok(Some(delta)),
      Location::Outside => Ok(None),
    }
  }

  fn approx_quad_control(&self, t: f64) -> Result<Point, console_core_never::Never> {
    let p1 = self.p0 + (self.p1 - self.p0) * 1.5;
    let p2 = self.p3 + (self.p2 - self.p3) * 1.5;
    Ok(p1.lerp(p2, t))
  }

  fn try_approx_quadratic(
    &self,
    accuracy: f64,
  ) -> Result<Option<QuadBez>, console_core_never::Never> {
    let control = Line::new(self.p0, self.p1).crossing_point(Line::new(self.p2, self.p3));
    let q1 = match (
      control,
      self.p1 == self.p2,
      self.p0 == self.p1,
      self.p2 == self.p3,
    ) {
      (Some(point), _, _, _) => point,
      (None, true, true, _) | (None, true, _, true) => self.p1,
      (None, _, _, _) => return Ok(None),
    };
    let quad = QuadBez::new(self.p0, q1, self.p3);
    let Ok(fit) = self.check_quad(quad, Vec2::ZERO, Accuracy(accuracy));
    Ok(fit.map(|_| quad))
  }

  fn split_into_n(
    &self,
    n: u32,
  ) -> Result<impl Iterator<Item = CubicBez>, console_core_never::Never> {
    let Ok(mut storage) = self.exact_pieces(n);
    let Ok((a, b, c, d)) = self.parameters();
    let dt = 1.0 / f64::from(n);
    let delta_2 = dt * dt;
    let delta_3 = dt * delta_2;

    Ok((0..n).map(move |i| {
      match storage.pop() {
        Some(piece) => return piece,
        None => {}
      }

      let t1 = f64::from(i) * dt;
      let t1_2 = t1 * t1;
      let a1 = a * delta_3;
      let b1 = (3.0 * a * t1 + b) * delta_2;
      let c1 = (2.0 * b * t1 + c + 3.0 * a * t1_2) * dt;
      let d1 = a * t1 * t1_2 + b * t1_2 + c * t1 + d;
      let Ok(result) = CubicBez::from_parameters([a1, b1, c1, d1]);
      result
    }))
  }

  fn exact_pieces(&self, n: u32) -> Result<FixedVec<CubicBez, 6>, Never> {
    let mut storage = FixedVec::<_, 6>::new();

    match n {
      2 => {
        let (l, r) = self.subdivide();
        storage.extend([r, l]);
      }
      3 => {
        let Ok((left, mid, right)) = self.subdivide_3();
        storage.extend([right, mid, left]);
      }
      4 => {
        let (l, r) = self.subdivide();
        let (ll, lr) = l.subdivide();
        let (rl, rr) = r.subdivide();
        storage.extend([rr, rl, lr, ll]);
      }
      6 => {
        let (l, r) = self.subdivide();
        let Ok((l1, l2, l3)) = l.subdivide_3();
        let Ok((r1, r2, r3)) = r.subdivide_3();
        storage.extend([r3, r2, r1, l3, l2, l1]);
      }
      _ => (),
    }

    Ok(storage)
  }

  fn parameters(&self) -> Result<(Vec2, Vec2, Vec2, Vec2), console_core_never::Never> {
    let c = (self.p1 - self.p0) * 3.0;
    let b = (self.p2 - self.p1) * 3.0 - c;
    let d = self.p0.to_vec2();
    let a = self.p3.to_vec2() - d - c - b;
    Ok((a, b, c, d))
  }

  #[must_use]
  fn from_parameters([a, b, c, d]: [Vec2; 4]) -> Result<Self, console_core_never::Never> {
    let p0 = d.to_point();
    let p1 = {
      let Ok(result) = c.div_exact(3.0);
      result
    }
    .to_point()
      + d;
    let p2 = {
      let Ok(result) = (b + c).div_exact(3.0);
      result
    }
    .to_point()
      + p1.to_vec2();
    let p3 = (a + d + c + b).to_point();
    Ok(CubicBez::new(p0, p1, p2, p3))
  }

  fn subdivide_3(&self) -> Result<(CubicBez, CubicBez, CubicBez), console_core_never::Never> {
    let (p0, p1, p2, p3) = (
      self.p0.to_vec2(),
      self.p1.to_vec2(),
      self.p2.to_vec2(),
      self.p3.to_vec2(),
    );

    let one_27th = 27.0_f64.recip();
    let mid1 = ((8.0 * p0 + 12.0 * p1 + 6.0 * p2 + p3) * one_27th).to_point();
    let deriv1 = (p3 + 3.0 * p2 - 4.0 * p0) * one_27th;
    let mid2 = ((p0 + 6.0 * p1 + 12.0 * p2 + 8.0 * p3) * one_27th).to_point();
    let deriv2 = (4.0 * p3 - 3.0 * p1 - p0) * one_27th;

    let left = CubicBez::new(
      self.p0,
      {
        let Ok(result) = (2.0 * p0 + p1).div_exact(3.0);
        result
      }
      .to_point(),
      mid1 - deriv1,
      mid1,
    );
    let mid = CubicBez::new(mid1, mid1 + deriv1, mid2 - deriv2, mid2);
    let right = CubicBez::new(
      mid2,
      mid2 + deriv2,
      {
        let Ok(result) = (p2 + 2.0 * p3).div_exact(3.0);
        result
      }
      .to_point(),
      self.p3,
    );
    Ok((left, mid, right))
  }

  fn fit_inside(&self, distance: f64) -> Result<Location, Never> {
    let mut pending = FixedVec::<_, 21>::new();
    pending.push((*self, 0_u8));

    for _ in 0..2_097_151 {
      let (curve, depth) = match pending.pop() {
        Some(next) => next,
        None => return Ok(Location::Inside),
      };
      let Ok(location) = curve.check_piece(Accuracy(distance), depth, &mut pending);

      match location {
        Location::Inside => {}
        Location::Outside => return Ok(Location::Outside),
      }
    }

    Ok(Location::from(pending.is_empty()))
  }

  fn check_piece(
    self,
    distance: Accuracy<f64>,
    depth: u8,
    pending: &mut FixedVec<(Self, u8), 21>,
  ) -> Result<Location, Never> {
    let Ok(step) = self.check_distance(distance, depth);

    match step {
      DistanceCheck::Inside => Ok(Location::Inside),
      DistanceCheck::Outside => Ok(Location::Outside),
      DistanceCheck::Split => {
        let (left, right) = self.subdivide();
        pending.push((right, depth.wrapping_add(1)));
        pending.push((left, depth.wrapping_add(1)));
        Ok(Location::Inside)
      }
    }
  }

  fn check_distance(
    &self,
    Accuracy(limit): Accuracy<f64>,
    depth: u8,
  ) -> Result<DistanceCheck, Never> {
    match (
      self.p1.to_vec2().hypot() <= limit,
      self.p2.to_vec2().hypot() <= limit,
    ) {
      (true, true) => return Ok(DistanceCheck::Inside),
      _ => {}
    }

    let mid =
      (self.p0.to_vec2() + 3.0 * (self.p1.to_vec2() + self.p2.to_vec2()) + self.p3.to_vec2())
        * 0.125;

    Ok(match (mid.hypot().partial_cmp(&limit), depth) {
      (Some(Less | Equal), 0..20) => DistanceCheck::Split,
      _ => DistanceCheck::Outside,
    })
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (
        self.p0.is_finite(),
        self.p1.is_finite(),
        self.p2.is_finite(),
        self.p3.is_finite()
      ),
      (true, true, true, true)
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!(
      (
        self.p0.is_nan(),
        self.p1.is_nan(),
        self.p2.is_nan(),
        self.p3.is_nan()
      ),
      (false, false, false, false)
    )
  }

  #[must_use]
  pub fn inflections(&self) -> FixedVec<f64, 2> {
    let a = self.p1 - self.p0;
    let b = (self.p2 - self.p1) - a;
    let c = (self.p3 - self.p0) - 3. * (self.p2 - self.p1);
    solve_quadratic(a.cross(b), a.cross(c), b.cross(c))
      .iter()
      .copied()
      .reject(|t| !(0.0..=1.0).contains(t))
      .collect()
  }

  #[must_use]
  pub fn tangents_to_point(&self, p: Point) -> FixedVec<f64, 4> {
    let Ok((a, b, c, d_orig)) = self.parameters();
    let d = d_orig - p.to_vec2();

    let c4 = b.cross(a);
    let c3 = 2.0 * c.cross(a);
    let c2 = c.cross(b) + 3.0 * d.cross(a);
    let c1 = 2.0 * d.cross(b);
    let c0 = d.cross(c);
    solve_quartic(c0, c1, c2, c3, c4)
      .iter()
      .copied()
      .reject(|t| !(0.0..=1.0).contains(t))
      .collect()
  }

  pub(crate) fn regularize_cusp(
    &self,
    dimension: f64,
  ) -> Result<CubicBez, console_core_never::Never> {
    let Ok(candidate) = self.detect_cusp(dimension);
    let mut curve = *self;

    match candidate {
      Some(kind) => {
        let Ok(start) = Self::adjust_control(self.p0, self.p1, &kind, Accuracy(dimension));
        let Ok(end) = Self::adjust_control(self.p3, self.p2, &kind, Accuracy(dimension));
        curve.p1 = start;
        curve.p2 = end;
      }
      None => {}
    }

    Ok(curve)
  }

  fn adjust_control(
    endpoint: Point,
    control: Point,
    kind: &CuspType,
    Accuracy(dimension): Accuracy<f64>,
  ) -> Result<Point, Never> {
    let delta = control - endpoint;
    let length = delta.hypot();

    Ok(match (kind, length > 2.0 * dimension) {
      (CuspType::Loop, _) => control + (dimension / length) * delta,
      (CuspType::DoubleInflection, true) => control - (dimension / length) * delta,
      (CuspType::DoubleInflection, false) => control,
    })
  }

  fn detect_cusp(&self, dimension: f64) -> Result<Option<CuspType>, console_core_never::Never> {
    let d01 = self.p1 - self.p0;
    let d02 = self.p2 - self.p0;
    let d03 = self.p3 - self.p0;
    let d12 = self.p2 - self.p1;
    let d23 = self.p3 - self.p2;
    let det_012 = d01.cross(d02);
    let det_123 = d12.cross(d23);
    let det_013 = d01.cross(d03);
    let det_023 = d02.cross(d03);

    match (
      det_012 * det_123 > 0.0,
      det_012 * det_013 < 0.0,
      det_012 * det_023 < 0.0,
    ) {
      (true, true, true) => {}
      _ => return Ok(None),
    }

    let q = self.deriv();
    let nearest = q.nearest(Point::ORIGIN, 1e-9);
    let d = q.eval(nearest.t);
    let d2 = q.deriv().eval(nearest.t);
    let cross = d.to_vec2().cross(d2.to_vec2());

    match nearest
      .distance_sq
      .powi(3)
      .partial_cmp(&(cross * dimension).powi(2))
    {
      Some(Less | Equal) => Self::cusp_kind([det_012, det_013, det_023]).map(Some),
      Some(Greater) | None => Ok(None),
    }
  }

  fn cusp_kind([a0, a1, a2]: [f64; 3]) -> Result<CuspType, Never> {
    let a = 3. * a0 + a2 - 2. * a1;
    let b = -3. * a0 + a1;

    Ok(match (b * b - 4. * a * a0).partial_cmp(&0.0) {
      Some(Greater) => CuspType::DoubleInflection,
      Some(Less | Equal) | None => CuspType::Loop,
    })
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

    let p1 = self.p1;
    let p2 = self.p2;
    let a = end.y - 3.0 * p2.y + 3.0 * p1.y - start.y;
    let b = 3.0 * (p2.y - 2.0 * p1.y + start.y);
    let c = 3.0 * (p1.y - start.y);
    let d = start.y - y;

    let roots = solve_cubic(d, c, b, a);

    match roots.into_iter().find(|t| (0.0..=1.0).contains(t)) {
      Some(t) => Ok(t),
      None => Ok(f64::from(u8::from((end.y - y).abs() < (start.y - y).abs()))),
    }
  }
}

pub struct CubicBezIter {
  cubic: CubicBez,
  ix: u8,
}

impl Shape for CubicBez {
  type PathElementsIter<'iter> = CubicBezIter;

  #[inline]
  fn path_elements(&self, _tolerance: f64) -> CubicBezIter {
    CubicBezIter {
      cubic: *self,
      ix: 0,
    }
  }

  #[inline(always)]
  fn area(&self) -> f64 {
    0.0
  }

  #[inline]
  fn perimeter(&self, accuracy: f64) -> f64 {
    self.arclen(accuracy)
  }

  #[inline(always)]
  fn winding(&self, _pt: Point) -> i32 {
    0
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    ParamCurveExtrema::bounding_box(self)
  }
}

impl Iterator for CubicBezIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let next = self.ix.checked_add(1)?;
    self.ix = next;

    match self.ix {
      1 => Some(PathEl::MoveTo(self.cubic.p0)),
      2 => Some(PathEl::CurveTo(self.cubic.p1, self.cubic.p2, self.cubic.p3)),
      _ => None,
    }
  }
}

impl ParamCurve for CubicBez {
  #[inline]
  fn eval(&self, t: f64) -> Point {
    let mt = 1.0 - t;
    let v = self.p0.to_vec2() * (mt * mt * mt)
      + (self.p1.to_vec2() * (mt * mt * 3.0)
        + (self.p2.to_vec2() * (mt * 3.0) + self.p3.to_vec2() * t) * t)
        * t;
    v.to_point()
  }

  fn subsegment(&self, range: Range<f64>) -> CubicBez {
    let (t0, t1) = (range.start, range.end);
    let p0 = self.eval(t0);
    let p3 = self.eval(t1);
    let d = self.deriv();
    let scale = (t1 - t0) * (1.0 / 3.0);
    let p1 = p0 + scale * d.eval(t0).to_vec2();
    let p2 = p3 - scale * d.eval(t1).to_vec2();
    CubicBez { p0, p1, p2, p3 }
  }

  #[inline]
  fn subdivide(&self) -> (CubicBez, CubicBez) {
    let pm = self.eval(0.5);
    (
      CubicBez::new(
        self.p0,
        self.p0.midpoint(self.p1),
        ((self.p0.to_vec2() + self.p1.to_vec2() * 2.0 + self.p2.to_vec2()) * 0.25).to_point(),
        pm,
      ),
      CubicBez::new(
        pm,
        ((self.p1.to_vec2() + self.p2.to_vec2() * 2.0 + self.p3.to_vec2()) * 0.25).to_point(),
        self.p2.midpoint(self.p3),
        self.p3,
      ),
    )
  }

  #[inline(always)]
  fn start(&self) -> Point {
    self.p0
  }

  #[inline(always)]
  fn end(&self) -> Point {
    self.p3
  }
}

impl ParamCurveDeriv for CubicBez {
  type DerivResult = QuadBez;

  #[inline]
  fn deriv(&self) -> QuadBez {
    QuadBez::new(
      (3.0 * (self.p1 - self.p0)).to_point(),
      (3.0 * (self.p2 - self.p1)).to_point(),
      (3.0 * (self.p3 - self.p2)).to_point(),
    )
  }
}

fn arclen_quadrature_core(
  coeffs: &[(f64, f64)],
  dm: Vec2,
  dm1: Vec2,
  dm2: Vec2,
) -> Result<f64, console_core_never::Never> {
  Ok(
    coeffs
      .iter()
      .map(|&(wi, xi)| {
        let d = dm + dm2 * (xi * xi);
        let dpx = (d + dm1 * xi).hypot();
        let dmx = (d - dm1 * xi).hypot();
        (2.25f64.sqrt() * wi) * (dpx + dmx)
      })
      .sum::<f64>(),
  )
}

use console_core_curve_geometry::integration::{Accuracy, Estimate, integrate};

fn arclen_estimate(
  c: CubicBez,
  Accuracy(accuracy): Accuracy<f64>,
) -> Result<Estimate<f64>, console_core_never::Never> {
  let d03 = c.p3 - c.p0;
  let d01 = c.p1 - c.p0;
  let d12 = c.p2 - c.p1;
  let d23 = c.p3 - c.p2;
  let lp_lc = d01.hypot() + d12.hypot() + d23.hypot() - d03.hypot();
  let dd1 = d12 - d01;
  let dd2 = d23 - d12;

  let dm = 0.25 * (d01 + d23) + 0.5 * d12;
  let dm1 = 0.5 * (dd2 + dd1);
  let dm2 = 0.25 * (dd2 - dd1);

  let est = GAUSS_LEGENDRE_COEFFS_8
    .iter()
    .map(|&(wi, xi)| {
      wi * {
        let d_norm2 = (dm + dm1 * xi + dm2 * (xi * xi)).hypot2();
        let dd_norm2 = (dm1 + dm2 * (2.0 * xi)).hypot2();
        dd_norm2 / d_norm2
      }
    })
    .sum::<f64>();

  for (error, weights) in [
    (
      (est.powi(3) * 2.5e-6).min(3e-2),
      GAUSS_LEGENDRE_COEFFS_8_HALF,
    ),
    (
      (est.powi(6) * 1.5e-11).min(9e-3),
      GAUSS_LEGENDRE_COEFFS_16_HALF,
    ),
  ] {
    match (error * lp_lc).partial_cmp(&accuracy) {
      Some(Less) => return arclen_quadrature_core(weights, dm, dm1, dm2).map(Estimate::Accept),
      Some(Equal | Greater) | None => {}
    }
  }

  let error = (est.powi(9) * 3.5e-16).min(3.5e-3) * lp_lc;
  let Ok(best) = arclen_quadrature_core(GAUSS_LEGENDRE_COEFFS_24_HALF, dm, dm1, dm2);

  Ok(match error.partial_cmp(&accuracy) {
    Some(Less) => Estimate::Accept(best),
    Some(Equal | Greater) | None => Estimate::Refine(best),
  })
}

impl ParamCurveArclen for CubicBez {
  fn arclen(&self, accuracy: f64) -> f64 {
    let Ok(result) = integrate(
      *self,
      Accuracy(accuracy),
      20,
      |c| c.subdivide(),
      arclen_estimate,
    );
    result
  }
}

impl ParamCurveArea for CubicBez {
  #[inline]
  fn signed_area(&self) -> f64 {
    (self.p0.x * (6.0 * self.p1.y + 3.0 * self.p2.y + self.p3.y)
      + 3.0
        * (self.p1.x * (-2.0 * self.p0.y + self.p2.y + self.p3.y)
          - self.p2.x * (self.p0.y + self.p1.y - 2.0 * self.p3.y))
      - self.p3.x * (self.p0.y + 3.0 * self.p1.y + 6.0 * self.p2.y))
      * (1.0 / 20.0)
  }
}

impl ParamCurveNearest for CubicBez {
  fn nearest(&self, p: Point, accuracy: f64) -> Nearest {
    let q0 = self.p0 - p;
    let q1 = 3.0 * (self.p1 - self.p0);
    let q2 = 3.0 * (self.p0.to_vec2() - 2.0 * self.p1.to_vec2() + self.p2.to_vec2());
    let q3 =
      -self.p0.to_vec2() + 3.0 * self.p1.to_vec2() - 3.0 * self.p2.to_vec2() + self.p3.to_vec2();

    let c0 = q0.dot(q1);
    let c1 = q1.hypot2() + 2.0 * q2.dot(q0);
    let c2 = 3.0 * (q2.dot(q1) + q3.dot(q0));
    let c3 = 4.0 * q3.dot(q1) + 2.0 * q2.hypot2();
    let c4 = 5.0 * q3.dot(q2);
    let c5 = 3.0 * q3.hypot2();

    let roots = polycool::Poly::new([c0, c1, c2, c3, c4, c5]).roots_between(0.0, 1.0, accuracy);
    let Ok(nearest) = Nearest::on_curve(self, p, roots.iter().copied());
    nearest
  }
}

impl ParamCurveCurvature for CubicBez {}

impl ParamCurveExtrema for CubicBez {
  fn extrema(&self) -> FixedVec<f64, MAX_EXTREMA> {
    fn one_coord(
      result: &mut FixedVec<f64, MAX_EXTREMA>,
      [d0, d1, d2]: [f64; 3],
    ) -> Result<(), console_core_never::Never> {
      let a = d0 - 2.0 * d1 + d2;
      let b = 2.0 * (d1 - d0);
      let c = d0;
      let roots = solve_quadratic(c, b, a);

      result.extend(
        roots
          .iter()
          .copied()
          .reject(|&t| !matches!((t > 0.0, t < 1.0), (true, true))),
      );
      Ok(())
    }

    let mut result = FixedVec::new();
    let d0 = self.p1 - self.p0;
    let d1 = self.p2 - self.p1;
    let d2 = self.p3 - self.p2;
    let Ok(()) = one_coord(&mut result, [d0.x, d1.x, d2.x]);
    let Ok(()) = one_coord(&mut result, [d0.y, d1.y, d2.y]);
    result.sort_by(f64::total_cmp);
    result
  }
}

impl Mul<CubicBez> for Affine {
  type Output = CubicBez;

  #[inline]
  fn mul(self, c: CubicBez) -> CubicBez {
    CubicBez {
      p0: self * c.p0,
      p1: self * c.p1,
      p2: self * c.p2,
      p3: self * c.p3,
    }
  }
}

impl Iterator for ToQuads {
  type Item = (f64, f64, QuadBez);

  #[inline]
  fn next(&mut self) -> Option<(f64, f64, QuadBez)> {
    match crate::decision::Equality::from(self.i == self.n) {
      crate::decision::Equality::Equal => {
        return None;
      }
      crate::decision::Equality::Unequal => {}
    }

    let t0 = f64::from(self.i) / f64::from(self.n);
    let t1 = f64::from(self.i.wrapping_add(1)) / f64::from(self.n);
    let seg = self.c.subsegment(t0..t1);
    let p1x2 = 3.0 * seg.p1.to_vec2() - seg.p0.to_vec2();
    let p2x2 = 3.0 * seg.p2.to_vec2() - seg.p3.to_vec2();
    let result = QuadBez::new(seg.p0, ((p1x2 + p2x2) / 4.0).to_point(), seg.p3);

    self.i = self.i.wrapping_add(1);

    Some((t0, t1, result))
  }

  fn size_hint(&self) -> (NativeSize, Option<NativeSize>) {
    let Ok(remaining) = console_core_number_conversion::index(self.n.wrapping_sub(self.i));
    (remaining, Some(remaining))
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "cubics_to_quadratic_splines preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply cubics_to_quadratic_splines coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn cubics_to_quadratic_splines(
  curves: &[CubicBez],
  accuracy: f64,
) -> Option<Vec<QuadSpline>> {
  (1..=MAX_SPLINE_SPLIT.wrapping_add(1)).find_map(|order| {
    curves
      .iter()
      .map(|curve| {
        let Ok(candidate) = curve.approx_spline_n(order, accuracy);
        candidate
      })
      .collect()
  })
}

#[cfg(test)]
mod tests {
  use crate::{
    Affine, CubicBez, Nearest, ParamCurve, ParamCurveArclen, ParamCurveArea, ParamCurveDeriv,
    ParamCurveExtrema, ParamCurveNearest, Point, QuadBez, QuadSpline,
    cubics_to_quadratic_splines,
  };
  use alloc::{vec, vec::Vec};
  use console_core_curve_geometry::bezier::Parameter;

  #[test]
  fn cubicbez_deriv() {
    let c = CubicBez::new(
      (0.0, 0.0),
      (1.0 / 3.0, 0.0),
      (2.0 / 3.0, 1.0 / 3.0),
      (1.0, 1.0),
    );
    let deriv = c.deriv();

    let n = 10;

    for i in 0..=n {
      let t = f64::from(i) * f64::from(n).recip();
      let delta = 1e-6;
      let p = c.eval(t);
      let p1 = c.eval(t + delta);
      let d_approx = (p1 - p) * delta.recip();
      let d = deriv.eval(t).to_vec2();
      assert!((d - d_approx).hypot() < delta * 2.0);
    }
  }

  #[test]
  fn cubicbez_arclen() {
    let c = CubicBez::new(
      (0.0, 0.0),
      (1.0 / 3.0, 0.0),
      (2.0 / 3.0, 1.0 / 3.0),
      (1.0, 1.0),
    );
    let true_arclen = 0.5 * 5.0f64.sqrt() + 0.25 * (2.0 + 5.0f64.sqrt()).ln();

    for i in 0..12 {
      let accuracy = 0.1f64.powi(i);
      let error = c.arclen(accuracy) - true_arclen;
      assert!(error.abs() < accuracy);
    }
  }

  #[test]
  fn cubicbez_inv_arclen() {
    let c = CubicBez::new(
      (0.0, 0.0),
      (100.0 / 3.0, 0.0),
      (200.0 / 3.0, 100.0 / 3.0),
      (100.0, 100.0),
    );
    let true_arclen = 100.0 * (0.5 * 5.0f64.sqrt() + 0.25 * (2.0 + 5.0f64.sqrt()).ln());

    for i in 0..12 {
      let accuracy = 0.1f64.powi(i);
      let n = 10;

      for j in 0..=n {
        let arc = f64::from(j) * (f64::from(n).recip() * true_arclen);
        let t = c.inv_arclen(arc, accuracy * 0.5);
        let actual_arc = c.subsegment(0.0..t).arclen(accuracy * 0.5);
        assert!(
          (arc - actual_arc).abs() < accuracy,
          "at accuracy {accuracy:e}, wanted {actual_arc} got {arc}"
        );
      }
    }

    let accuracy = true_arclen * 1.1;
    let arc = true_arclen * 0.5;
    let t = c.inv_arclen(arc, accuracy);
    let actual_arc = c.subsegment(0.0..t).arclen(accuracy);
    assert!(
      (arc - actual_arc).abs() < 2.0 * accuracy,
      "at accuracy {accuracy:e}, want {actual_arc} got {arc}"
    );
  }

  #[test]
  fn cubicbez_inv_arclen_accuracy() {
    let c = CubicBez::new((0.2, 0.73), (0.35, 1.08), (0.85, 1.08), (1.0, 0.73));
    let true_t = c.inv_arclen(0.5, 1e-12);

    for i in 1..12 {
      let accuracy = (0.1f64).powi(i);
      let approx_t = c.inv_arclen(0.5, accuracy);
      assert!((approx_t - true_t).abs() <= accuracy);
    }
  }

  #[test]
  fn cubicbez_signed_area_linear() {
    let c = CubicBez::new(
      (1.0, 0.0),
      (2.0 / 3.0, 1.0 / 3.0),
      (1.0 / 3.0, 2.0 / 3.0),
      (0.0, 1.0),
    );
    let epsilon = 1e-12;
    assert_eq!((Affine::rotate(0.5) * c).signed_area(), 0.5);
    assert!(((Affine::rotate(0.5) * c).signed_area() - 0.5).abs() < epsilon);
    assert!(((Affine::translate((0.0, 1.0)) * c).signed_area() - 1.0).abs() < epsilon);
    assert!(((Affine::translate((1.0, 0.0)) * c).signed_area() - 1.0).abs() < epsilon);
  }

  #[test]
  fn cubicbez_signed_area() {
    let c = CubicBez::new((1.0, 0.0), (2.0 / 3.0, 1.0), (1.0 / 3.0, 1.0), (0.0, 1.0));
    let epsilon = 1e-12;
    assert!((c.signed_area() - 0.75).abs() < epsilon);
    assert!(((Affine::rotate(0.5) * c).signed_area() - 0.75).abs() < epsilon);
    assert!(((Affine::translate((0.0, 1.0)) * c).signed_area() - 1.25).abs() < epsilon);
    assert!(((Affine::translate((1.0, 0.0)) * c).signed_area() - 1.25).abs() < epsilon);
  }

  #[test]
  fn cubicbez_nearest() {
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

    let c = CubicBez::new((0.0, 0.0), (1.0 / 3.0, 0.0), (2.0 / 3.0, 0.0), (1.0, 1.0));
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.1, 0.001)), 1e-6),
      Parameter(0.1),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.2, 0.008)), 1e-6),
      Parameter(0.2),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.3, 0.027)), 1e-6),
      Parameter(0.3),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.4, 0.064)), 1e-6),
      Parameter(0.4),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.5, 0.125)), 1e-6),
      Parameter(0.5),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.6, 0.216)), 1e-6),
      Parameter(0.6),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.7, 0.343)), 1e-6),
      Parameter(0.7),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.8, 0.512)), 1e-6),
      Parameter(0.8),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((0.9, 0.729)), 1e-6),
      Parameter(0.9),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((1.0, 1.0)), 1e-6),
      Parameter(1.0),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((1.1, 1.1)), 1e-6),
      Parameter(1.0),
    );
    let Ok(()) = verify(
      c.nearest(crate::Point::from((-0.1, 0.0)), 1e-6),
      Parameter(0.0),
    );
    let a = Affine::rotate(0.5);
    let Ok(()) = verify(
      (a * c).nearest(a * Point::new(0.1, 0.001), 1e-6),
      Parameter(0.1),
    );
  }

  #[test]
  fn nearest_with_coincident_controls() {
    let curve = CubicBez::new(
      (461.0, 123.0),
      (460.99999999999994, 123.00000000000004),
      (111.0, 319.0),
      (111.0, 319.0),
    );
    let p = Point::new(282.0379003395483, 223.21877580985594);
    let eps = 0.0005;
    let nearest = curve.nearest(p, eps);
    let q = curve.eval(nearest.t);
    let r = curve.eval(0.5075474297354187);

    assert!((q - p).hypot() <= (r - p).hypot() + eps);
  }

  #[test]
  fn degenerate_to_quads() {
    let c = CubicBez::new((0., 9.), (6., 6.), (12., 3.0), (18., 0.0));
    let quads = c.to_quads(1e-6).collect::<Vec<_>>();
    assert_eq!(quads.len(), 1, "{:?}", quads);
  }

  #[test]
  fn cubicbez_extrema() {
    let q = CubicBez::new((0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0));
    let extrema = q.extrema();
    assert_eq!(extrema.len(), 1);
    assert!(matches!(extrema.as_slice(), [t] if (t-0.5).abs()<1e-6));

    let q_2 = CubicBez::new((0.4, 0.5), (0.0, 1.0), (1.0, 0.0), (0.5, 0.4));
    let extrema_2 = q_2.extrema();
    assert_eq!(extrema_2.len(), 4);
  }

  #[test]
  fn cubicbez_toquads() {
    let c = CubicBez::new((0.0, 0.0), (1.0 / 3.0, 0.0), (2.0 / 3.0, 0.0), (1.0, 1.0));

    for i in 0..10 {
      let accuracy = 0.1f64.powi(i);
      let mut worst: f64 = 0.0;

      for (t0, t1, q) in c.to_quads(accuracy) {
        let epsilon = 1e-12;
        assert!((q.start() - c.eval(t0)).hypot() < epsilon);
        assert!((q.end() - c.eval(t1)).hypot() < epsilon);
        let n = 4;

        for j in 0..=n {
          let t = f64::from(j) * f64::from(n).recip();
          let p = q.eval(t);
          let err = (p.y - p.x.powi(3)).abs();
          worst = worst.max(err);
          assert!(err < accuracy, "got {err} wanted {accuracy}");
        }
      }
    }
  }

  #[test]
  fn cubicbez_approx_spline() -> Result<(), &'static str> {
    let c1 = CubicBez::new(
      (550.0, 258.0),
      (1044.0, 482.0),
      (2029.0, 1841.0),
      (1934.0, 1554.0),
    );

    let Ok(quad) = c1.try_approx_quadratic(344.0);
    let expected = QuadBez::new(
      Point::new(550.0, 258.0),
      Point::new(1673.665720592873, 767.5164401068898),
      Point::new(1934.0, 1554.0),
    );
    assert!(quad.is_some());
    assert_eq!(quad, Some(expected));

    let Ok(rejected) = c1.try_approx_quadratic(343.0);
    assert!(rejected.is_none());

    let Ok(candidate) = c1.approx_spline_n(2, 343.0);
    let spline = candidate.ok_or("expected quadratic spline")?;
    let expected_2 = [
      Point::new(550.0, 258.0),
      Point::new(920.5, 426.0),
      Point::new(2005.25, 1769.25),
      Point::new(1934.0, 1554.0),
    ];
    assert_eq!(spline.points().len(), expected_2.len());

    for (got, &wanted) in spline.points().iter().zip(expected_2.iter()) {
      assert!(got.distance(wanted) < 5.0);
    }

    let fine_spline = c1.approx_spline(5.0);
    let expected_3 = [
      Point::new(550.0, 258.0),
      Point::new(673.5, 314.0),
      Point::new(984.8777777777776, 584.2666666666667),
      Point::new(1312.6305555555557, 927.825),
      Point::new(1613.1194444444443, 1267.425),
      Point::new(1842.7055555555555, 1525.8166666666666),
      Point::new(1957.75, 1625.75),
      Point::new(1934.0, 1554.0),
    ];
    assert!(fine_spline.is_some());
    let spline_2 = fine_spline.ok_or("expected quadratic fine_spline")?;
    assert_eq!(spline_2.points().len(), expected_3.len());

    for (got, &wanted) in spline_2.points().iter().zip(expected_3.iter()) {
      assert!(got.distance(wanted) < 5.0);
    }

    Ok(())
  }

  #[test]
  fn cubicbez_cubics_to_quadratic_splines() -> Result<(), &'static str> {
    let curves = vec![
      CubicBez::new(
        (550.0, 258.0),
        (1044.0, 482.0),
        (2029.0, 1841.0),
        (1934.0, 1554.0),
      ),
      CubicBez::new(
        (859.0, 384.0),
        (1998.0, 116.0),
        (1596.0, 1772.0),
        (8.0, 1824.0),
      ),
      CubicBez::new(
        (1090.0, 937.0),
        (418.0, 1300.0),
        (125.0, 91.0),
        (104.0, 37.0),
      ),
    ];
    let converted =
      cubics_to_quadratic_splines(&curves, 5.0).ok_or("expected quadratic spline")?;
    assert_eq!(converted.len(), 3);
    assert!(converted.iter().all(|spline| spline.points().len() == 8));
    let first = converted.first().ok_or("missing first spline")?;
    let control = first.points().get(1).ok_or("missing first control")?;
    let next = first.points().get(2).ok_or("missing second control")?;
    assert!(control.distance(Point::new(673.5, 314.0)) < 0.0001);
    assert!(next.distance(Point::new(88639.0 / 90.0, 52584.0 / 90.0)) < 0.0001);
    Ok(())
  }

  #[test]
  fn cubicbez_approx_spline_div_exact() -> Result<(), &'static str> {
    let cubic = CubicBez::new(
      Point::new(408.0, 321.0),
      Point::new(408.0, 452.0),
      Point::new(342.0, 560.0),
      Point::new(260.0, 560.0),
    );
    let spline = cubic
      .approx_spline(1.0)
      .ok_or("expected quadratic spline")?;
    assert_eq!(
      spline.points(),
      &[
        Point::new(408.0, 321.0),
        Point::new(408.0, 386.5),
        Point::new(368.16666666666663, 495.0833333333333),
        Point::new(301.0, 560.0),
        Point::new(260.0, 560.0)
      ]
    );
    Ok(())
  }

  #[test]
  fn cubicbez_inflections() {
    let c = CubicBez::new((0., 0.), (0.8, 1.), (0.2, 1.), (1., 0.));
    let inflections = c.inflections();
    assert_eq!(inflections.len(), 2);
    assert!(matches!(inflections.as_slice(), [a, _] if (a-0.311018).abs()<1e-6));
    assert!(matches!(inflections.as_slice(), [_, b] if (b-0.688982).abs()<1e-6));
    let c_2 = CubicBez::new((0., 0.), (1., 1.), (2., -1.), (3., 0.));
    let single = c_2.inflections();
    assert_eq!(single.len(), 1);
    assert!(matches!(single.as_slice(),[a] if (a-0.5).abs()<1e-6));
    let c_3 = CubicBez::new((0., 0.), (1., 1.), (2., 1.), (3., 0.));
    let inflections_2 = c_3.inflections();
    assert_eq!(inflections_2.len(), 0);
  }

  #[test]
  fn cubic_to_quadratic_matches_python() {
    let cubic = CubicBez {
      p0: crate::Point::from((796.0, 319.0)),
      p1: crate::Point::from((727.0, 314.0)),
      p2: crate::Point::from((242.0, 303.0)),
      p3: crate::Point::from((106.0, 303.0)),
    };

    assert!(matches!(cubic.approx_spline_n(7, 1.0), Ok(Some(_))));

    assert!(cubics_to_quadratic_splines(&[cubic], 0.001).is_some());
  }

  #[test]
  fn cubic_to_quadratic_all_points_equal() -> Result<(), &'static str> {
    let pt = Point::new(5.0, 5.0);
    let cubic = CubicBez::new(pt, pt, pt, pt);
    let quads = cubics_to_quadratic_splines(&[cubic], 0.1).ok_or("expected quadratic spline")?;
    assert_eq!(quads, [QuadSpline::new(vec![pt, pt, pt])]);
    Ok(())
  }

  #[test]
  fn cubic_to_quadratic_3_points_equal_single_quad_within_tolerance() -> Result<(), &'static str>
  {
    let p0 = Point::new(5.0, 5.0);
    let p1 = Point::new(5.0, 5.1);
    let cubic = CubicBez::new(p0, p0, p0, p1);
    let quads = cubics_to_quadratic_splines(&[cubic], 0.1).ok_or("expected quadratic spline")?;

    assert_eq!(quads, [QuadSpline::new(vec![p0, p0, p1])]);
    Ok(())
  }

  #[test]
  fn cubic_to_quadratic_3_points_equal_exceeding_tolerance() -> Result<(), &'static str> {
    let p0 = Point::new(5.0, 5.0);
    let p1 = Point::new(5.0, 5.1);
    let cubic = CubicBez::new(p0, p0, p0, p1);
    let quads = cubics_to_quadratic_splines(&[cubic], 0.01).ok_or("expected quadratic spline")?;

    assert_eq!(
      quads,
      [QuadSpline::new(vec![
        p0,
        p0,
        crate::Point::from((5.0, 5.025)),
        p1
      ])]
    );
    Ok(())
  }

  #[test]
  fn cubics_to_quadratic_splines_matches_python() -> Result<(), &'static str> {
    let light = CubicBez::new((378., 608.), (378., 524.), (355., 455.), (266., 455.));
    let regular = CubicBez::new((367., 607.), (367., 511.), (338., 472.), (243., 472.));
    let bold = CubicBez::new(
      (372.425, 593.05),
      (372.425, 524.95),
      (355.05, 485.95),
      (274., 485.95),
    );
    let qsplines = cubics_to_quadratic_splines(&[light, regular, bold], 1.0)
      .ok_or("expected quadratic spline")?;
    assert_eq!(
      qsplines,
      [
        QuadSpline::new(vec![
          crate::Point::from((378.0, 608.0)),
          crate::Point::from((378.0, 566.0)),
          crate::Point::from((359.0833333333333, 496.5)),
          crate::Point::from((310.5, 455.0)),
          crate::Point::from((266.0, 455.0)),
        ]),
        QuadSpline::new(vec![
          crate::Point::from((367.0, 607.0)),
          crate::Point::from((367.0, 559.0)),
          crate::Point::from((344.5833333333333, 499.49999999999994)),
          crate::Point::from((290.5, 472.0)),
          crate::Point::from((243.0, 472.0)),
        ]),
        QuadSpline::new(vec![
          crate::Point::from((372.425, 593.05)),
          crate::Point::from((372.425, 559.0)),
          crate::Point::from((356.98333333333335, 511.125)),
          crate::Point::from((314.525, 485.95)),
          crate::Point::from((274.0, 485.95)),
        ]),
      ]
    );
    Ok(())
  }
}
