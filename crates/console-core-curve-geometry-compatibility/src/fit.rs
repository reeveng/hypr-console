//! Subdivision stops at depth 20 with a chord approximation. Planning falls back
//! to subdivision above 2^20 leaves, at most 2^21 - 1 intervals in the tree.
//! An implementation of cubic Bézier curve fitting based on a quartic
//! solver making signed area and moment match the source curve.
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_iteration::reject::*;
use core::cmp::Ordering::{Equal, Greater, Less};
use core::ops::Range;

use alloc::vec::Vec;

use console_core_fixed_capacity_vectors::FixedVec;

use crate::{
  Affine, BezPath, CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveNearest, Point, Vec2,
  common::{
    GAUSS_LEGENDRE_COEFFS_16, factor_quartic_inner, solve_cubic, solve_itp_fallible,
    solve_quadratic,
  },
};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ParamCurveFit preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurveFit coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurveFit {
  fn sample_pt_tangent(&self, t: f64, sign: f64) -> CurveFitSample;

  fn sample_pt_deriv(&self, t: f64) -> (Point, Vec2);

  #[must_use]
  fn moment_integrals(&self, range: Range<f64>) -> (f64, f64, f64) {
    let t0 = 0.5 * (range.start + range.end);
    let dt = 0.5 * (range.end - range.start);
    let (a, x, y) = GAUSS_LEGENDRE_COEFFS_16
      .iter()
      .map(|(wi, xi)| {
        let t = t0 + xi * dt;
        let (p, d) = self.sample_pt_deriv(t);
        let a = wi * d.x * p.y;
        let x = p.x * a;
        let y = p.y * a;
        (a, x, y)
      })
      .fold((0.0, 0.0, 0.0), |(a0, x0, y0), (a1, x1, y1)| {
        (a0 + a1, x0 + x1, y0 + y1)
      });
    (a * dt, x * dt, y * dt)
  }

  fn break_cusp(&self, range: Range<f64>) -> Option<f64>;
}

#[derive(Clone, Copy)]
pub struct CurveFitSample {
  pub p: Point,
  pub tangent: Vec2,
}

impl CurveFitSample {
  fn intersect(&self, c: CubicBez) -> Result<FixedVec<f64, 3>, console_core_never::Never> {
    let p1 = 3.0 * (c.p1 - c.p0);
    let p2 = 3.0 * c.p2.to_vec2() - 6.0 * c.p1.to_vec2() + 3.0 * c.p0.to_vec2();
    let p3 = (c.p3 - c.p0) - 3.0 * (c.p2 - c.p1);
    let c0 = (c.p0 - self.p).dot(self.tangent);
    let c1 = p1.dot(self.tangent);
    let c2 = p2.dot(self.tangent);
    let c3 = p3.dot(self.tangent);
    Ok(
      solve_cubic(c0, c1, c2, c3)
        .into_iter()
        .reject(|t| !(0.0..=1.0).contains(t))
        .collect(),
    )
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "fit_to_bezpath preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply fit_to_bezpath coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn fit_to_bezpath(source: &impl ParamCurveFit, accuracy: f64) -> BezPath {
  let mut path = BezPath::new();
  let Ok(()) = fit_range(source, 0.0..1.0, Accuracy(accuracy), &mut path);
  path
}

use console_core_curve_geometry::integration::Accuracy;
use console_core_never::Never;

enum FitStep<T> {
  Emit(CubicBez),
  Divide(T),
}

fn fit_range(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  accuracy: Accuracy<f64>,
  path: &mut BezPath,
) -> Result<(), Never> {
  let mut pending = alloc::vec![(range, 0_u8)];

  for _ in 0..2_097_151 {
    let (interval, depth) = match pending.pop() {
      Some(next) => next,
      None => return Ok(()),
    };
    let Ok(step) = fit_step(source, interval.clone(), accuracy, depth);

    match step {
      FitStep::Emit(c) => {
        let Ok(()) = append(path, c);
      }
      FitStep::Divide(t) => {
        let next = depth.wrapping_add(1);
        pending.push((t..interval.end, next));
        pending.push((interval.start..t, next));
      }
    }
  }

  Ok(())
}

fn append(path: &mut BezPath, c: CubicBez) -> Result<(), Never> {
  match path.elements() {
    [] => path.move_to(c.p0),
    [_, ..] => {}
  }

  path.curve_to(c.p1, c.p2, c.p3);
  Ok(())
}

fn fit_step(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  Accuracy(accuracy): Accuracy<f64>,
  depth: u8,
) -> Result<FitStep<f64>, Never> {
  let start = source.sample_pt_tangent(range.start, 1.0).p;
  let end = source.sample_pt_tangent(range.end, -1.0).p;

  match start
    .distance_squared(end)
    .partial_cmp(&(accuracy * accuracy))
  {
    Some(Less | Equal) => {
      let Ok(line) = try_fit_line(source, Accuracy(accuracy), range.clone(), start, end);

      match line {
        Some((curve, _)) => return Ok(FitStep::Emit(curve)),
        None => {}
      }
    }
    Some(Greater) | None => {}
  }

  let Ok(step) = candidate(source, range.clone(), Accuracy(accuracy));
  step.limit([start, end], range, depth)
}

impl FitStep<f64> {
  fn limit(self, [start, end]: [Point; 2], range: Range<f64>, depth: u8) -> Result<Self, Never> {
    match self {
      FitStep::Divide(t) => match (depth, t > range.start, t < range.end) {
        (0..20, true, true) => Ok(self),
        _ => Ok(FitStep::Emit(CubicBez::new(
          start,
          start.lerp(end, 1.0 / 3.0),
          end.lerp(start, 1.0 / 3.0),
          end,
        ))),
      },
      FitStep::Emit(_) => Ok(self),
    }
  }
}

fn candidate(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  Accuracy(accuracy): Accuracy<f64>,
) -> Result<FitStep<f64>, Never> {
  match source.break_cusp(range.clone()) {
    Some(t) => Ok(FitStep::Divide(t)),
    None => match fit_to_cubic(source, range.clone(), accuracy) {
      Some((curve, _)) => Ok(FitStep::Emit(curve)),
      None => Ok(FitStep::Divide(0.5 * (range.start + range.end))),
    },
  }
}

const N_SAMPLE: u32 = 20;

struct SquaredError<T>(T);

enum DistanceMode {
  Ray,
  CheckArc,
}

struct CurveDist {
  samples: FixedVec<CurveFitSample, 20>,
  arcparams: FixedVec<f64, 20>,
  range: Range<f64>,
  mode: DistanceMode,
}

impl CurveDist {
  fn from_curve(
    source: &impl ParamCurveFit,
    range: Range<f64>,
  ) -> Result<Self, console_core_never::Never> {
    let step = (range.end - range.start) * (1.0 / f64::from(N_SAMPLE.wrapping_add(1)));
    let mut last = source.sample_pt_tangent(range.start, 1.0).tangent;
    let mut mode = DistanceMode::Ray;
    let mut samples = FixedVec::new();

    for i in 1..=N_SAMPLE.wrapping_add(1) {
      let sample = source.sample_pt_tangent(range.start + f64::from(i) * step, 1.0);
      let cross = sample.tangent.cross(last);
      let dot = sample.tangent.dot(last);

      match cross.abs().partial_cmp(&(0.2 * dot.abs())) {
        Some(Greater) => mode = DistanceMode::CheckArc,
        Some(Less | Equal) | None => {}
      }

      last = sample.tangent;

      match i.cmp(&N_SAMPLE) {
        Less | Equal => samples.push(sample),
        Greater => {}
      }
    }

    Ok(CurveDist {
      samples,
      arcparams: FixedVec::default(),
      range,
      mode,
    })
  }

  fn compute_arc_params(
    &mut self,
    source: &impl ParamCurveFit,
  ) -> Result<(), console_core_never::Never> {
    const N_SUBSAMPLE: u32 = 10;
    let (start, end) = (self.range.start, self.range.end);
    let dt =
      (end - start) * (1.0 / f64::from(N_SAMPLE.wrapping_add(1).wrapping_mul(N_SUBSAMPLE)));
    let mut arclen = 0.0;

    for i in 0..N_SAMPLE.wrapping_add(1) {
      for j in 0..N_SUBSAMPLE {
        let t = start + dt * (f64::from(i.wrapping_mul(N_SUBSAMPLE).wrapping_add(j)) + 0.5);
        let (_, deriv) = source.sample_pt_deriv(t);
        arclen += deriv.hypot();
      }

      match i.partial_cmp(&N_SAMPLE) {
        Some(Less) => {
          self.arcparams.push(arclen);
        }
        Some(Equal | Greater) | None => {}
      }
    }

    let arclen_inv = arclen.recip();

    for x in &mut self.arcparams {
      *x *= arclen_inv;
    }

    Ok(())
  }

  fn eval_arc(
    &self,
    c: CubicBez,
    SquaredError(acc2): SquaredError<f64>,
  ) -> Result<Option<f64>, console_core_never::Never> {
    const EPS: f64 = 1e-9;
    let c_arclen = c.arclen(EPS);
    let mut max_err2 = 0.0;

    for (sample, s) in self.samples.iter().zip(&self.arcparams) {
      let t = c.inv_arclen(c_arclen * s, EPS);
      let err = sample.p.distance_squared(c.eval(t));
      max_err2 = err.max(max_err2);

      match max_err2.partial_cmp(&acc2) {
        Some(Greater) => {
          return Ok(None);
        }
        Some(Less | Equal) | None => {}
      }
    }

    Ok(Some(max_err2))
  }

  fn eval_ray(
    &self,
    c: CubicBez,
    SquaredError(acc2): SquaredError<f64>,
  ) -> Result<Option<f64>, console_core_never::Never> {
    let mut max_err2 = 0.0;

    for sample in &self.samples {
      let mut best = acc2 + 1.0;

      for t in {
        let Ok(result) = sample.intersect(c);
        result
      } {
        let err = sample.p.distance_squared(c.eval(t));
        best = best.min(err);
      }

      max_err2 = best.max(max_err2);

      match max_err2.partial_cmp(&acc2) {
        Some(Greater) => {
          return Ok(None);
        }
        Some(Less | Equal) | None => {}
      }
    }

    Ok(Some(max_err2))
  }

  fn eval_dist(
    &mut self,
    source: &impl ParamCurveFit,
    c: CubicBez,
    SquaredError(acc2): SquaredError<f64>,
  ) -> Result<Option<f64>, console_core_never::Never> {
    let Ok(candidate) = self.eval_ray(c, SquaredError(acc2));

    match (&self.mode, candidate) {
      (DistanceMode::Ray, _) | (_, None) => return Ok(candidate),
      (DistanceMode::CheckArc, Some(_)) => {}
    }

    match crate::decision::Occupancy::from(self.arcparams.is_empty()) {
      crate::decision::Occupancy::Empty => {
        let Ok(()) = self.compute_arc_params(source);
      }
      crate::decision::Occupancy::Occupied => {}
    }

    self.eval_arc(c, SquaredError(acc2))
  }
}

const D_PENALTY_ELBOW: f64 = 0.65;
const D_PENALTY_SLOPE: f64 = 2.0;

fn try_fit_line(
  source: &impl ParamCurveFit,
  Accuracy(accuracy): Accuracy<f64>,
  range: Range<f64>,
  start: Point,
  end: Point,
) -> Result<Option<(CubicBez, f64)>, console_core_never::Never> {
  let acc2 = accuracy * accuracy;
  let chord_l = Line::new(start, end);
  const SHORT_N: u32 = 7;
  let mut max_err2 = 0.0;
  let dt = (range.end - range.start) / f64::from(SHORT_N.wrapping_add(1));

  for i in 0..SHORT_N {
    let t = range.start + f64::from(i.wrapping_add(1)) * dt;
    let p = source.sample_pt_deriv(t).0;
    let err2 = chord_l.nearest(p, accuracy).distance_sq;

    match err2.partial_cmp(&acc2) {
      Some(Greater) => {
        return Ok(None);
      }
      Some(Less | Equal) | None => {}
    }

    max_err2 = err2.max(max_err2);
  }

  let p1 = start.lerp(end, 1.0 / 3.0);
  let p2 = end.lerp(start, 1.0 / 3.0);
  let c = CubicBez::new(start, p1, p2, end);
  Ok(Some((c, max_err2)))
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "fit_to_cubic preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply fit_to_cubic coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn fit_to_cubic(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  accuracy: f64,
) -> Option<(CubicBez, f64)> {
  let start = source.sample_pt_tangent(range.start, 1.0);
  let end = source.sample_pt_tangent(range.end, -1.0);
  let d = end.p - start.p;
  let chord2 = d.hypot2();
  let acc2 = accuracy * accuracy;

  match chord2.partial_cmp(&acc2) {
    Some(Less | Equal) => {
      return {
        let Ok(result) = try_fit_line(source, Accuracy(accuracy), range, start.p, end.p);
        result
      };
    }
    Some(Greater) | None => {}
  }

  let th = d.atan2();

  fn mod_2pi(th: f64) -> Result<f64, console_core_never::Never> {
    let th_scaled = th * core::f64::consts::FRAC_1_PI * 0.5;
    Ok(core::f64::consts::PI * 2.0 * (th_scaled - th_scaled.round()))
  }

  let Ok(th0) = mod_2pi(start.tangent.atan2() - th);
  let Ok(th1) = mod_2pi(th - end.tangent.atan2());

  let (mut area, mut x, mut y) = source.moment_integrals(range.clone());
  let (x0, y0) = (start.p.x, start.p.y);
  let (dx, dy) = (d.x, d.y);

  area -= dx * (y0 + 0.5 * dy);

  let dy_3 = dy * (1. / 3.);
  x -= dx * (x0 * y0 + 0.5 * (x0 * dy + y0 * dx) + dy_3 * dx);
  let y_squared = y0 * y0;
  y -= dx * (y_squared + y0 * dy + dy_3 * dy);

  x -= x0 * area;
  y = 0.5 * y - y0 * area;

  let moment = d.x * x + d.y * y;

  let chord2_inv = chord2.recip();
  let unit_area = area * chord2_inv;
  let mx = moment * chord2_inv.powi(2);

  let chord = chord2.sqrt();
  let aff = Affine::translate(start.p.to_vec2()) * Affine::rotate(th) * Affine::scale(chord);
  let Ok(mut curve_dist) = CurveDist::from_curve(source, range);
  let Ok(candidates) = cubic_fit(CubicFitArguments {
    th0,
    th1,
    area: unit_area,
    mx,
  });
  let Ok(best) = curve_dist.best_match(source, candidates, aff, SquaredError(acc2));
  best
}

impl CurveDist {
  fn best_match(
    &mut self,
    source: &impl ParamCurveFit,
    candidates: Fits,
    aff: Affine,
    SquaredError(acc2): SquaredError<f64>,
  ) -> Result<Option<(CubicBez, f64)>, Never> {
    let mut best = None;
    let mut limit = acc2;

    for (candidate, d0, d1) in candidates {
      let curve = aff * candidate;
      let Ok(score) = self.eval_dist(source, curve, SquaredError(acc2));
      let err = match score {
        Some(error) => error,
        None => continue,
      };
      let penalty = 1.0 + (d0.max(d1) - D_PENALTY_ELBOW).max(0.0) * D_PENALTY_SLOPE;
      let weighted = err * penalty.powi(2);

      match weighted.partial_cmp(&limit) {
        Some(Less) => {
          limit = weighted;
          best = Some((curve, weighted));
        }
        Some(Equal | Greater) | None => {}
      }
    }

    Ok(best)
  }
}

type Fits = FixedVec<(CubicBez, f64, f64), 4>;

fn fit_roots([a0, a1, a2, a3, a4]: [f64; 5]) -> Result<Option<FixedVec<f64, 4>>, Never> {
  const EPS: f64 = 1e-12;
  let mut roots = FixedVec::new();

  match (
    a4.abs() > EPS,
    a3.abs() > EPS,
    [a2, a1, a0].iter().any(|a| a.abs() > EPS),
  ) {
    (true, _, _) => {
      let quads = factor_quartic_inner(a3 / a4, a2 / a4, a1 / a4, a0 / a4, false);
      let Ok(()) = append_roots(&mut roots, quads);
    }
    (false, true, _) => roots.extend(solve_cubic(a0, a1, a2, a3)),
    (false, false, true) => roots.extend(solve_quadratic(a0, a1, a2)),
    (false, false, false) => return Ok(None),
  }

  Ok(Some(roots))
}

fn append_roots(
  roots: &mut FixedVec<f64, 4>,
  quads: Option<FixedVec<(f64, f64), 2>>,
) -> Result<(), Never> {
  for (b, c) in quads.into_iter().flatten() {
    let pair = solve_quadratic(c, b, 1.0);

    match pair.as_slice() {
      [] => roots.push(-0.5 * b),
      [_, ..] => roots.extend(pair),
    }
  }

  Ok(())
}

fn arms([d, s0, s1, s01, area]: [f64; 5]) -> Result<Option<[f64; 2]>, Never> {
  let (first, last) = match d.partial_cmp(&0.0) {
    Some(Greater) => {
      let last = (d * s0 - area * (10. / 3.)) / (0.5 * d * s01 - s1);

      match last.partial_cmp(&0.0) {
        Some(Greater) => (d, last),
        Some(Less | Equal) | None => (s1 / s01, 0.0),
      }
    }
    Some(Less | Equal) | None => (0.0, s0 / s01),
  };
  Ok(matches!((first >= 0.0, last >= 0.0), (true, true)).then_some([first, last]))
}

fn cubic_fit(
  CubicFitArguments { th0, th1, area, mx }: CubicFitArguments<f64>,
) -> Result<Fits, Never> {
  let (s0, c0) = th0.sin_cos();
  let (s1, c1) = th1.sin_cos();
  let a4 = -9.
    * c0
    * (((2. * s1 * c1 * c0 + s0 * (2. * c1 * c1 - 1.)) * c0 - 2. * s1 * c1) * c0 - c1 * c1 * s0);
  let a3 = 12.
    * ((((c1 * (30. * area * c1 - s1) - 15. * area) * c0 + 2. * s0
      - c1 * s0 * (c1 + 30. * area * s1))
      * c0
      + c1 * (s1 - 15. * area * c1))
      * c0
      - s0 * c1 * c1);
  let a2 = 12.
    * ((((70. * mx + 15. * area) * s1 * s1 + c1 * (9. * s1 - 70. * c1 * mx - 5. * c1 * area))
      * c0
      - 5. * s0 * s1 * (3. * s1 - 4. * c1 * (7. * mx + area)))
      * c0
      - c1 * (9. * s1 - 70. * c1 * mx - 5. * c1 * area));
  let a1 = 16.
    * (((12. * s0 - 5. * c0 * (42. * mx - 17. * area)) * s1
      - 70. * c1 * (3. * mx - area) * s0
      - 75. * c0 * c1 * area * area)
      * s1
      - 75. * c1 * c1 * area * area * s0);
  let a0 = 80. * s1 * (42. * s1 * mx - 25. * area * (s1 - c1 * area));

  let Ok(roots) = fit_roots([a0, a1, a2, a3, a4]);
  let s01 = s0 * c1 + s1 * c0;
  let mut curves = Fits::new();

  match roots {
    None => curves.push((
      CubicBez::new((0., 0.), (1. / 3., 0.), (2. / 3., 0.), (1., 0.)),
      1. / 3.,
      1. / 3.,
    )),
    Some(values) => {
      for [first, last] in values.into_iter().flat_map(|d| {
        let Ok(pair) = arms([d, s0, s1, s01, area]);
        pair
      }) {
        let c = CubicBez::new(
          (0., 0.),
          (first * c0, first * s0),
          (1.0 - last * c1, last * s1),
          (1., 0.),
        );
        curves.push((c, first, last));
      }
    }
  }

  Ok(curves)
}

struct CubicFitArguments<T> {
  th0: T,
  th1: T,
  area: T,
  mx: T,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "fit_to_bezpath_opt preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply fit_to_bezpath_opt coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn fit_to_bezpath_opt(source: &impl ParamCurveFit, accuracy: f64) -> BezPath {
  let mut pending = alloc::vec![0.0..1.0];
  let mut path = BezPath::new();

  for _ in 0..1_048_576 {
    let Ok(action) = fit_pending(source, Accuracy(accuracy), pending.pop(), &mut path);

    match action {
      CuspAction::Split(branches) => pending.extend(branches),
      CuspAction::Fallback => return fit_to_bezpath(source, accuracy),
      CuspAction::Continue => {}
      CuspAction::Finished => return path,
    }
  }

  fit_to_bezpath(source, accuracy)
}

enum CuspAction<T> {
  Split([Range<T>; 2]),
  Fallback,
  Continue,
  Finished,
}

fn fit_pending(
  source: &impl ParamCurveFit,
  accuracy: Accuracy<f64>,
  pending: Option<Range<f64>>,
  path: &mut BezPath,
) -> Result<CuspAction<f64>, Never> {
  let range = match pending {
    Some(interval) => interval,
    None => return Ok(CuspAction::Finished),
  };
  let Ok(cusp) = fit_to_bezpath_opt_inner(source, accuracy, range.clone(), path);
  cusp_action(range, cusp)
}

fn cusp_action(range: Range<f64>, cusp: Option<f64>) -> Result<CuspAction<f64>, Never> {
  Ok(match cusp {
    None => CuspAction::Continue,
    Some(t) => match (t > range.start, t < range.end) {
      (true, true) => CuspAction::Split([t..range.end, range.start..t]),
      _ => CuspAction::Fallback,
    },
  })
}

enum Attempt<T> {
  Cusp(T),
  Fitted(CubicBez),
  Retry(T),
}

fn attempt(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  Accuracy(accuracy): Accuracy<f64>,
) -> Result<Attempt<f64>, Never> {
  match source.break_cusp(range.clone()) {
    Some(t) => return Ok(Attempt::Cusp(t)),
    None => {}
  }

  assess(fit_to_cubic(source, range, accuracy), Accuracy(accuracy))
}

fn assess(
  candidate: Option<(CubicBez, f64)>,
  Accuracy(accuracy): Accuracy<f64>,
) -> Result<Attempt<f64>, Never> {
  Ok(match candidate {
    Some((curve, squared)) => match squared.sqrt().partial_cmp(&accuracy) {
      Some(Less) => Attempt::Fitted(curve),
      Some(Equal | Greater) | None => Attempt::Retry(squared.sqrt()),
    },
    None => Attempt::Retry(2.0 * accuracy),
  })
}

fn fit_to_bezpath_opt_inner(
  source: &impl ParamCurveFit,
  Accuracy(accuracy): Accuracy<f64>,
  range: Range<f64>,
  path: &mut BezPath,
) -> Result<Option<f64>, console_core_never::Never> {
  let Ok(first) = attempt(source, range.clone(), Accuracy(accuracy));
  let err = match first {
    Attempt::Cusp(t) => return Ok(Some(t)),
    Attempt::Fitted(c) => {
      let Ok(()) = append(path, c);
      return Ok(None);
    }
    Attempt::Retry(error) => error,
  };
  refine_plan(source, range, [err, accuracy], path)
}

fn refine_plan(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  [err, accuracy]: [f64; 2],
  path: &mut BezPath,
) -> Result<Option<f64>, Never> {
  let Ok(plan) = plan_segments(source, range.clone(), Accuracy(accuracy));
  let (n, last_err) = match plan {
    Plan::Cusp(t) => return Ok(Some(t)),
    Plan::Fallback => {
      let Ok(()) = fit_range(source, range, Accuracy(accuracy), path);
      return Ok(None);
    }
    Plan::Segments(n, error) => (n, error),
  };

  let x = match refine_target(source, range.clone(), [accuracy, err, last_err], n) {
    Ok(value) => value,
    Err(cusp) => return Ok(Some(cusp)),
  };
  let selected = FitPlan {
    n,
    accuracy,
    target: x,
  };
  let Ok(output) = selected.render(source, range.clone());
  emit_plan(source, range, Accuracy(accuracy), output, path)
}

fn emit_plan(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  Accuracy(accuracy): Accuracy<f64>,
  output: Output<f64>,
  path: &mut BezPath,
) -> Result<Option<f64>, Never> {
  match output {
    Output::Cusp(t) => Ok(Some(t)),
    Output::Fallback => {
      let Ok(()) = fit_range(source, range, Accuracy(accuracy), path);
      Ok(None)
    }
    Output::Curves(curves) => {
      for c in curves {
        let Ok(()) = append(path, c);
      }

      Ok(None)
    }
  }
}

fn refine_target(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  [accuracy, err, last_err]: [f64; 3],
  n: u32,
) -> Result<f64, f64> {
  let f = |x| {
    fit_opt_err_delta(
      source,
      FitOptErrDeltaArguments {
        accuracy: x,
        limit: accuracy,
      },
      range.clone(),
      n,
    )
  };
  solve_itp_fallible(
    f,
    crate::common::Bracket {
      interval: [0., accuracy],
      epsilon: 1e-9,
      extra: 1,
      k1: 0.2 / accuracy,
      values: [-err, accuracy - last_err],
    },
  )
  .map(|(_, high)| high)
}

struct FitPlan<T> {
  n: u32,
  accuracy: T,
  target: T,
}

enum SegmentFit<T> {
  Cusp(T),
  Fallback,
  More(CubicBez, T),
  Last(CubicBez),
}

enum Output<T> {
  Cusp(T),
  Fallback,
  Curves(Vec<CubicBez>),
}

impl FitPlan<f64> {
  fn render(&self, source: &impl ParamCurveFit, range: Range<f64>) -> Result<Output<f64>, Never> {
    let mut curves = Vec::new();
    let mut start = range.start;

    for step in 1..=self.n {
      let Ok(segment) = self.segment(source, start..range.end, step);

      match segment {
        SegmentFit::Cusp(t) => return Ok(Output::Cusp(t)),
        SegmentFit::Fallback => return Ok(Output::Fallback),
        SegmentFit::Last(curve) => {
          curves.push(curve);
          break;
        }
        SegmentFit::More(curve, end) => {
          curves.push(curve);
          start = end;
        }
      }
    }

    Ok(Output::Curves(curves))
  }

  fn segment(
    &self,
    source: &impl ParamCurveFit,
    range: Range<f64>,
    step: u32,
  ) -> Result<SegmentFit<f64>, Never> {
    let end = match self.next(source, range.clone(), step) {
      Ok(t) => t,
      Err(t) => return Ok(SegmentFit::Cusp(t)),
    };

    Ok(
      match (
        fit_to_cubic(source, range.start..end, self.accuracy),
        end.partial_cmp(&range.end),
      ) {
        (None, _) => SegmentFit::Fallback,
        (Some((curve, _)), Some(Equal)) => SegmentFit::Last(curve),
        (Some((curve, _)), _) => SegmentFit::More(curve, end),
      },
    )
  }

  fn next(&self, source: &impl ParamCurveFit, range: Range<f64>, step: u32) -> Result<f64, f64> {
    match step.cmp(&self.n) {
      Equal | Greater => return Ok(range.end),
      Less => {}
    }

    let Ok(next) = fit_opt_segment(source, Accuracy(self.target), range.clone());

    match next {
      FitResult::ParamVal(t) => Ok(t),
      FitResult::SegmentError(_) => Ok(range.end),
      FitResult::CuspFound(t) => Err(t),
    }
  }
}

fn measure_one_seg(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  [limit, missing]: [f64; 2],
) -> Result<f64, Never> {
  Ok(match fit_to_cubic(source, range, limit) {
    Some((_, err2)) => err2.sqrt(),
    None => missing,
  })
}

enum Plan<T> {
  Cusp(T),
  Fallback,
  Segments(u32, T),
}

fn plan_segments(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  Accuracy(accuracy): Accuracy<f64>,
) -> Result<Plan<f64>, Never> {
  let mut start = range.start;

  for n in 1..=1_048_576 {
    let Ok(step) = fit_opt_segment(source, Accuracy(accuracy), start..range.end);

    let Ok(plan) = step.plan(n, Parameter(start));

    match plan {
      ControlFlow::Continue(t) => start = t,
      ControlFlow::Break(outcome) => return Ok(outcome),
    }
  }

  Ok(Plan::Fallback)
}

use console_core_curve_geometry::bezier::Parameter;
use core::ops::ControlFlow;

impl FitResult {
  fn plan(
    self,
    n: u32,
    Parameter(start): Parameter<f64>,
  ) -> Result<ControlFlow<Plan<f64>, f64>, Never> {
    let outcome = match self {
      Self::ParamVal(t) => match t.partial_cmp(&start) {
        Some(Greater) => return Ok(ControlFlow::Continue(t)),
        Some(Less | Equal) | None => Plan::Fallback,
      },
      Self::SegmentError(error) => Plan::Segments(n, error),
      Self::CuspFound(t) => Plan::Cusp(t),
    };
    Ok(ControlFlow::Break(outcome))
  }
}

enum FitResult {
  ParamVal(f64),
  SegmentError(f64),
  CuspFound(f64),
}

fn fit_opt_segment(
  source: &impl ParamCurveFit,
  Accuracy(accuracy): Accuracy<f64>,
  range: Range<f64>,
) -> Result<FitResult, console_core_never::Never> {
  match source.break_cusp(range.clone()) {
    Some(t) => {
      return Ok(FitResult::CuspFound(t));
    }
    None => {}
  }

  let missing_err = accuracy * 2.0;
  let Ok(err) = measure_one_seg(source, range.clone(), [accuracy, missing_err]);

  match err.partial_cmp(&accuracy) {
    Some(Less | Equal) => {
      return Ok(FitResult::SegmentError(err));
    }
    Some(Greater) | None => {}
  }

  find_segment_end(source, range, [accuracy, err])
}

fn find_segment_end(
  source: &impl ParamCurveFit,
  range: Range<f64>,
  [accuracy, err]: [f64; 2],
) -> Result<FitResult, Never> {
  let (t0, t1) = (range.start, range.end);
  let f = |x| {
    let Ok(partial_error) = measure_one_seg(source, t0..x, [accuracy, 2.0 * accuracy]);
    Ok::<_, f64>(partial_error - accuracy)
  };
  const EPS: f64 = 1e-9;
  let k1 = 2.0 / (t1 - t0);

  Ok(
    match solve_itp_fallible(
      f,
      crate::common::Bracket {
        interval: [t0, t1],
        epsilon: EPS,
        extra: 1,
        k1,
        values: [-accuracy, err - accuracy],
      },
    ) {
      Ok((t1_2, _)) => FitResult::ParamVal(t1_2),
      Err(t) => FitResult::CuspFound(t),
    },
  )
}

fn fit_opt_err_delta(
  source: &impl ParamCurveFit,
  FitOptErrDeltaArguments { accuracy, limit }: FitOptErrDeltaArguments<f64>,
  range: Range<f64>,
  n: u32,
) -> Result<f64, f64> {
  let (mut t0, t1) = (range.start, range.end);

  for _ in 1..n {
    let Ok(step) = fit_opt_segment(source, Accuracy(accuracy), t0..t1);

    t0 = match step {
      FitResult::ParamVal(t0_2) => t0_2,

      FitResult::SegmentError(_) => return Ok(accuracy),
      FitResult::CuspFound(t) => return Err(t),
    }
  }

  let Ok(err) = measure_one_seg(source, t0..t1, [limit, accuracy * 2.0]);
  Ok(accuracy - err)
}

struct FitOptErrDeltaArguments<T> {
  accuracy: T,
  limit: T,
}
