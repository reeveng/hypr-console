//! Computation of offset curves of cubic Béziers.
//!
//! Subdivision uses a depth-first stack. At depth eight the current approximation
//! is emitted, limiting each input to 256 output curves including cusp splits.
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_fixed_capacity_vectors::FixedVec;
use core::cmp::Ordering::{Equal, Greater, Less};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

use crate::{
  BezPath, CubicBez, ParamCurve, ParamCurveDeriv, PathSeg, Point, QuadBez, Vec2,
  common::{solve_itp, solve_quadratic},
};

use console_core_curve_geometry::{bezier::Parameter, integration::Accuracy};
use console_core_never::Never;

struct Distance<T>(T);

struct CubicOffset<T> {
  c: CubicBez,
  q: QuadBez,
  d: T,
  cross: [T; 3],
  tolerance: T,
}

const CUSP_EPSILON: f64 = 1e-12;
const BLEND: f64 = 1e-3;
const MAX_DEPTH: u8 = 8;
const NINTHS: [f64; 8] = [1., 2., 3., 4., 5., 6., 7., 8.];

#[derive(Clone, Copy)]
struct Interval<T> {
  t0: T,
  t1: T,
  utan0: Vec2,
  utan1: Vec2,
  cusp0: T,
  cusp1: T,
  depth: u8,
}

struct ErrEval<T> {
  err_squared: T,
  unorms: [Vec2; 8],
  err_vecs: [Vec2; 8],
}

struct SubdivisionPoint<T> {
  t: T,
  utan: Vec2,
}

enum SplitPolicy {
  Unique,
  NearestEnd,
}

enum OffsetStep {
  Emit(CubicBez),
  Split([Interval<f64>; 2]),
}

impl Interval<f64> {
  fn split(
    &self,
    SubdivisionPoint { t, utan }: SubdivisionPoint<f64>,
    [before, after]: [f64; 2],
  ) -> Result<OffsetStep, Never> {
    let depth = self.depth.wrapping_add(1);
    Ok(OffsetStep::Split([
      Self {
        t1: t,
        utan1: utan,
        cusp1: before,
        depth,
        ..*self
      },
      Self {
        t0: t,
        utan0: utan,
        cusp0: after,
        depth,
        ..*self
      },
    ]))
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "offset_cubic preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call offset_cubic with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply offset_cubic coordinates and curve parameters as f64"
  )
)]
pub fn offset_cubic(c: CubicBez, d: f64, tolerance: f64, result: &mut BezPath) {
  result.truncate(0);

  const DIM_TUNE: f64 = 0.25;

  let Ok(c_regularized) = c.regularize_cusp(tolerance * DIM_TUNE);
  let Ok(co) = CubicOffset::new(c_regularized, Distance(d), Accuracy(tolerance));
  let Ok((tan0, tan1)) = PathSeg::Cubic(c).tangents();
  let utan0 = tan0.normalize();
  let utan1 = tan1.normalize();
  let [c0, c1, c2] = co.cross;
  let Ok(cusp0) = co.endpoint_cusp(co.q.p0, Distance(c0));
  let Ok(cusp1) = co.endpoint_cusp(co.q.p2, Distance(c0 + c1 + c2));
  result.move_to(c.p0 + d * utan0.turn_90());
  let initial = Interval {
    t0: 0.,
    t1: 1.,
    utan0,
    utan1,
    cusp0,
    cusp1,
    depth: 0,
  };
  let mut pending = FixedVec::<_, 9>::new();
  pending.push(initial);

  for _ in 0..511 {
    let interval = match pending.pop() {
      Some(next) => next,
      None => return,
    };
    let Ok(step) = co.step(&interval);

    match step {
      OffsetStep::Emit(curve) => result.curve_to(curve.p1, curve.p2, curve.p3),
      OffsetStep::Split([left, right]) => {
        pending.push(right);
        pending.push(left);
      }
    }
  }
}

impl CubicOffset<f64> {
  fn new(
    c: CubicBez,
    Distance(d): Distance<f64>,
    Accuracy(tolerance): Accuracy<f64>,
  ) -> Result<Self, console_core_never::Never> {
    let q = c.deriv();
    let d2 = 2.0 * d;
    let p1xp0 = q.p1.to_vec2().cross(q.p0.to_vec2());
    let p2xp0 = q.p2.to_vec2().cross(q.p0.to_vec2());
    let p2xp1 = q.p2.to_vec2().cross(q.p1.to_vec2());
    Ok(CubicOffset {
      c,
      q,
      d,
      cross: [
        d2 * p1xp0,
        d2 * (p2xp0 - 2.0 * p1xp0),
        d2 * (p2xp1 - p2xp0 + p1xp0),
      ],
      tolerance,
    })
  }

  fn cusp_sign(&self, Parameter(t): Parameter<f64>) -> Result<f64, console_core_never::Never> {
    let [c0, c1, c2] = self.cross;
    let ds2 = self.q.eval(t).to_vec2().hypot2();
    Ok(((c2 * t + c1) * t + c0) / (ds2 * ds2.sqrt()) + 1.0)
  }

  fn endpoint_cusp(
    &self,
    tan: Point,
    Distance(y): Distance<f64>,
  ) -> Result<f64, console_core_never::Never> {
    const TAN_DIST_EPSILON: f64 = 1e-12;
    let tan_dist = tan.to_vec2().hypot().max(TAN_DIST_EPSILON);
    let rsqrt = 1.0 / tan_dist;
    Ok(y * (rsqrt * rsqrt * rsqrt) + 1.0)
  }

  fn step(&self, rec: &Interval<f64>) -> Result<OffsetStep, Never> {
    match (rec.depth, (rec.cusp0 * rec.cusp1).partial_cmp(&0.0)) {
      (0..MAX_DEPTH, Some(Less)) => return self.split_cusp(rec),
      _ => {}
    }

    let Ok((curve, err)) = self.refine(rec);

    match (
      rec.depth,
      err
        .err_squared
        .partial_cmp(&(self.tolerance * self.tolerance)),
    ) {
      (0..MAX_DEPTH, Some(Greater)) => {
        let Ok(point) = self.find_subdivision_point(rec);
        let Ok(cusp) = self.cusp_sign(Parameter(point.t));
        rec.split(point, [cusp, cusp])
      }
      _ => Ok(OffsetStep::Emit(curve)),
    }
  }

  fn split_cusp(&self, rec: &Interval<f64>) -> Result<OffsetStep, Never> {
    let sign = rec.cusp1.signum();
    let f = |t| {
      let Ok(value) = self.cusp_sign(Parameter(t));
      sign * value
    };
    let k1 = 0.2 / (rec.t1 - rec.t0);
    let t = solve_itp(
      f,
      rec.t0,
      rec.t1,
      1e-12,
      1,
      k1,
      sign * rec.cusp0,
      sign * rec.cusp1,
    );
    let utan = self.q.eval(t).to_vec2().normalize();
    rec.split(
      SubdivisionPoint { t, utan },
      [
        CUSP_EPSILON.copysign(rec.cusp0),
        CUSP_EPSILON.copysign(rec.cusp1),
      ],
    )
  }

  fn refine(&self, rec: &Interval<f64>) -> Result<(CubicBez, ErrEval<f64>), Never> {
    let Ok((mut a, mut b)) = self.draw_arc(rec);
    let dt = (rec.t1 - rec.t0) * (1.0 / 9.0);
    let mut ts = NINTHS.map(|i| rec.t0 + i * dt);
    let Ok(mut c_approx) = self.apply(rec, [a, b]);
    let Ok(err_init) = self.eval_err(rec, c_approx, &mut ts);
    let mut err = err_init;

    for _ in 0..2 {
      match (err.err_squared).partial_cmp(&(self.tolerance * self.tolerance)) {
        Some(Less | Equal) => {
          break;
        }
        Some(Greater) | None => {}
      }

      let Ok((a2, b2)) = self.refine_least_squares(rec, [a, b], &err);
      let Ok(c_approx2) = self.apply(rec, [a2, b2]);
      let Ok(err2) = self.eval_err(rec, c_approx2, &mut ts);

      match err2.err_squared.partial_cmp(&err.err_squared) {
        Some(Equal | Greater) => {
          break;
        }
        Some(Less) | None => {}
      }

      err = err2;
      (a, b) = (a2, b2);
      c_approx = c_approx2;
    }

    Ok((c_approx, err))
  }

  #[must_use]
  fn apply(
    &self,
    rec: &Interval<f64>,
    [a, b]: [f64; 2],
  ) -> Result<CubicBez, console_core_never::Never> {
    let s = (1. / 3.) * (rec.t1 - rec.t0);
    let p0 = self.c.eval(rec.t0) + self.d * rec.utan0.turn_90();
    let l0 = s * self.q.eval(rec.t0).to_vec2().length() + a * self.d;
    let mut p1 = p0;

    match (l0 * rec.cusp0).partial_cmp(&(0.0)) {
      Some(Greater) => {
        p1 += l0 * rec.utan0;
      }
      Some(Less | Equal) | None => {}
    }

    let p3 = self.c.eval(rec.t1) + self.d * rec.utan1.turn_90();
    let mut p2 = p3;
    let l1 = s * self.q.eval(rec.t1).to_vec2().length() - b * self.d;

    match (l1 * rec.cusp1).partial_cmp(&(0.0)) {
      Some(Greater) => {
        p2 -= l1 * rec.utan1;
      }
      Some(Less | Equal) | None => {}
    }

    Ok(CubicBez::new(p0, p1, p2, p3))
  }

  fn draw_arc(&self, rec: &Interval<f64>) -> Result<(f64, f64), console_core_never::Never> {
    let th = rec.utan1.cross(rec.utan0).atan2(rec.utan1.dot(rec.utan0));
    let a = (2. / 3.) / (1.0 + (0.5 * th).cos()) * 2.0 * (0.5 * th).sin();
    let b = -a;
    Ok((a, b))
  }

  fn eval_err(
    &self,
    rec: &Interval<f64>,
    c_approx: CubicBez,
    ts: &mut [f64; 8],
  ) -> Result<ErrEval<f64>, console_core_never::Never> {
    let qa = c_approx.deriv();
    let mut err_squared = 0.0;
    let mut unorms = [Vec2::ZERO; 8];
    let mut err_vecs = [Vec2::ZERO; 8];

    for ((ninth, sample), (normal, error)) in NINTHS
      .into_iter()
      .zip(ts)
      .zip(unorms.iter_mut().zip(&mut err_vecs))
    {
      let ta = ninth * (1.0 / 9.0);
      let mut t = *sample;
      let p = self.c.eval(t);

      let pa = c_approx.eval(ta);
      let tana = qa.eval(ta).to_vec2();
      t += tana.dot(pa - p) / tana.dot(self.q.eval(t).to_vec2());
      t = t.max(rec.t0).min(rec.t1);
      *sample = t;
      let cusp = rec.cusp0.signum();
      let unorm = cusp * tana.normalize().turn_90();
      *normal = unorm;
      let p_new = self.c.eval(t) + self.d * unorm;
      let err_vec = pa - p_new;
      *error = err_vec;
      let mut dist_err_squared = err_vec.length_squared();

      match crate::decision::Precision::from(dist_err_squared.is_finite()) {
        crate::decision::Precision::NonFinite => {
          dist_err_squared = 1e12;
        }
        crate::decision::Precision::Finite => {}
      }

      err_squared = dist_err_squared.max(err_squared);
    }

    Ok(ErrEval {
      err_squared,
      unorms,
      err_vecs,
    })
  }

  #[must_use]
  fn refine_least_squares(
    &self,
    rec: &Interval<f64>,
    [a, b]: [f64; 2],
    err: &ErrEval<f64>,
  ) -> Result<(f64, f64), console_core_never::Never> {
    let mut aa = 0.0;
    let mut ab = 0.0;
    let mut ac = 0.0;
    let mut bb = 0.0;
    let mut bc = 0.0;

    for ((n, err_vec), (wa, wb)) in err
      .unorms
      .into_iter()
      .zip(err.err_vecs)
      .zip(A_WEIGHTS.into_iter().zip(B_WEIGHTS))
    {
      let c_n = err_vec.dot(n);
      let c_t = err_vec.cross(n);
      let a_n = wa * rec.utan0.dot(n);
      let a_t = wa * rec.utan0.cross(n);
      let b_n = wb * rec.utan1.dot(n);
      let b_t = wb * rec.utan1.cross(n);
      aa += a_n * a_n + BLEND * (a_t * a_t);
      ab += a_n * b_n + BLEND * a_t * b_t;
      ac += a_n * c_n + BLEND * a_t * c_t;
      bb += b_n * b_n + BLEND * (b_t * b_t);
      bc += b_n * c_n + BLEND * b_t * c_t;
    }

    let cross_squared = ab * ab;
    let idet = 1.0 / (self.d * (aa * bb - cross_squared));
    let delta_a = idet * (ac * bb - ab * bc);
    let delta_b = idet * (aa * bc - ac * ab);
    Ok((a - delta_a, b - delta_b))
  }

  fn find_subdivision_point(
    &self,
    rec: &Interval<f64>,
  ) -> Result<SubdivisionPoint<f64>, console_core_never::Never> {
    let t = 0.5 * (rec.t0 + rec.t1);
    let q_t = self.q.eval(t).to_vec2();
    let x0 = rec.utan0.cross(q_t).abs();
    let x1 = rec.utan1.cross(q_t).abs();
    const SUBDIVIDE_THRESH: f64 = 0.1;

    match (x0 > SUBDIVIDE_THRESH * x1, x1 > SUBDIVIDE_THRESH * x0) {
      (true, true) => {
        return Ok(SubdivisionPoint {
          t,
          utan: q_t.normalize(),
        });
      }
      _ => {}
    }

    let Ok(split) = self.bisect_tangents(rec);

    match split {
      Some(point) => Ok(point),
      None => self.half_turn(rec),
    }
  }

  fn bisect_tangents(&self, rec: &Interval<f64>) -> Result<Option<SubdivisionPoint<f64>>, Never> {
    let chord = self.c.eval(rec.t1) - self.c.eval(rec.t0);

    match (chord.cross(rec.utan0) * chord.cross(rec.utan1)).partial_cmp(&0.0) {
      Some(Less) => self.subdivide_for_tangent(
        rec.utan0,
        [rec.t0, rec.t1],
        rec.utan0 + rec.utan1,
        SplitPolicy::Unique,
      ),
      Some(Equal | Greater) | None => Ok(None),
    }
  }

  fn turn_samples(&self, rec: &Interval<f64>) -> Result<FixedVec<(f64, Vec2), 4>, Never> {
    let mut samples = FixedVec::<_, 4>::new();
    samples.push((rec.t0, rec.utan0));

    for t in self.c.inflections() {
      match (t.partial_cmp(&rec.t0), t.partial_cmp(&rec.t1)) {
        (Some(Greater), Some(Less)) => samples.push((t, self.q.eval(t).to_vec2())),
        _ => {}
      }
    }

    samples.push((rec.t1, rec.utan1));
    Ok(samples)
  }

  fn half_turn(&self, rec: &Interval<f64>) -> Result<SubdivisionPoint<f64>, Never> {
    let Ok(samples) = self.turn_samples(rec);
    let arcs = samples
      .array_windows::<2>()
      .map(|&[(start, base), (end, next)]| {
        let angle = base.cross(next).atan2(base.dot(next));
        ([start, end], base, angle)
      });
    let mut target = arcs.clone().map(|(_, _, angle)| angle.abs()).sum::<f64>() * 0.5;
    let mut origin = Some(rec.utan0);

    for (range, base, angle) in arcs {
      match angle.abs().partial_cmp(&target) {
        Some(Less) => {
          target -= angle.abs();
          origin = None;
        }
        Some(Equal | Greater) | None => {
          let tan = base.rotate_scale(Vec2::from_angle(target.copysign(angle)));
          let start = *origin.get_or_insert_with(|| base.normalize());
          let Ok(split) = self.subdivide_for_tangent(start, range, tan, SplitPolicy::NearestEnd);

          return self.split_or_midpoint(split, rec);
        }
      }
    }

    self.split_or_midpoint(None, rec)
  }

  fn split_or_midpoint(
    &self,
    split: Option<SubdivisionPoint<f64>>,
    rec: &Interval<f64>,
  ) -> Result<SubdivisionPoint<f64>, Never> {
    match split {
      Some(point) => return Ok(point),
      None => {}
    }

    let t = (rec.t0 + rec.t1) * 0.5;
    Ok(SubdivisionPoint {
      t,
      utan: self.q.eval(t).to_vec2().normalize(),
    })
  }

  #[must_use]
  fn subdivide_for_tangent(
    &self,
    utan0: Vec2,
    [t0, t1]: [f64; 2],
    tan: Vec2,
    policy: SplitPolicy,
  ) -> Result<Option<SubdivisionPoint<f64>>, console_core_never::Never> {
    let z0 = tan.cross(self.q.p0.to_vec2());
    let z1 = tan.cross(self.q.p1.to_vec2());
    let z2 = tan.cross(self.q.p2.to_vec2());
    let c0 = z0;
    let c1 = 2.0 * (z1 - z0);
    let c2 = (z2 - z1) - (z1 - z0);

    use console_core_iteration::Reject;
    let mut roots = solve_quadratic(c0, c1, c2)
      .into_iter()
      .reject(|root| !(t0..=t1).contains(root));

    match (roots.next(), roots.next(), policy) {
      (Some(t), None, _) => self.tangent_at(Parameter(t), tan, utan0),
      (_, _, SplitPolicy::Unique) => Ok(None),
      (_, _, SplitPolicy::NearestEnd) => {
        let start = self.q.eval(t0).to_vec2().length_squared();
        let end = self.q.eval(t1).to_vec2().length_squared();
        let t = match start.partial_cmp(&end) {
          Some(Greater) => t1,
          Some(Less | Equal) | None => t0,
        };
        Self::fallback(Parameter(t), tan, utan0)
      }
    }
  }

  fn tangent_at(
    &self,
    Parameter(t): Parameter<f64>,
    tan: Vec2,
    start: Vec2,
  ) -> Result<Option<SubdivisionPoint<f64>>, Never> {
    let q = self.q.eval(t).to_vec2();

    match q.length_squared().partial_cmp(&1e-12) {
      Some(Equal | Greater) => Ok(Some(SubdivisionPoint {
        t,
        utan: q.normalize(),
      })),
      Some(Less) | None => Self::fallback(Parameter(t), tan, start),
    }
  }

  fn fallback(
    Parameter(t): Parameter<f64>,
    tan: Vec2,
    start: Vec2,
  ) -> Result<Option<SubdivisionPoint<f64>>, Never> {
    let utan = match tan.length_squared().partial_cmp(&1e-12) {
      Some(Equal | Greater) => tan.normalize(),
      Some(Less) | None => start.turn_90(),
    };
    Ok(Some(SubdivisionPoint { t, utan }))
  }
}

const fn weight(Parameter(ninths): Parameter<f64>) -> Result<f64, console_core_never::Never> {
  let t = ninths / 9.0;
  let mt = 1.0 - t;
  Ok(3.0 * mt * t * mt)
}

const A_WEIGHTS: [f64; 8] = {
  let Ok(a) = weight(Parameter(1.0));
  let Ok(b) = weight(Parameter(2.0));
  let Ok(c) = weight(Parameter(3.0));
  let Ok(d) = weight(Parameter(4.0));
  let Ok(e) = weight(Parameter(5.0));
  let Ok(f) = weight(Parameter(6.0));
  let Ok(g) = weight(Parameter(7.0));
  let Ok(h) = weight(Parameter(8.0));
  [a, b, c, d, e, f, g, h]
};
const B_WEIGHTS: [f64; 8] = {
  let [a, b, c, d, e, f, g, h] = A_WEIGHTS;
  [h, g, f, e, d, c, b, a]
};

#[cfg(test)]
mod tests {
  use super::offset_cubic;
  use crate::{BezPath, CubicBez, PathEl};

  #[test]
  fn pathological_curves() {
    let curve = CubicBez {
      p0: crate::Point::from((-1236.3746269978635, 152.17981429574826)),
      p1: crate::Point::from((-1175.18662093517, 108.04721798590596)),
      p2: crate::Point::from((-1152.142883879584, 105.76260301083356)),
      p3: crate::Point::from((-1151.842639804639, 105.73040758939104)),
    };
    let offset = 3603.7267536453924;
    let accuracy = 0.1;

    let mut result = BezPath::new();
    offset_cubic(curve, offset, accuracy, &mut result);
    assert!(matches!(result.iter().next(), Some(PathEl::MoveTo(_))));

    let mut repeated = BezPath::new();
    offset_cubic(curve, offset, accuracy, &mut repeated);
    assert_eq!(result, repeated);
  }

  #[test]
  fn infinite_recursion() {
    const TOLERANCE: f64 = 0.1;
    const OFFSET: f64 = -0.5;
    let c = CubicBez::new(
      (1096.2962962962963, 593.902_439_024_390_3),
      (1043.6213991769548, 593.902_439_024_390_3),
      (1030.4526748971193, 593.902_439_024_390_3),
      (1_056.790_123_456_79, 593.902_439_024_390_3),
    );

    let mut result = BezPath::new();
    offset_cubic(c, OFFSET, TOLERANCE, &mut result);
  }

  #[test]
  fn test_cubic_offset_simple_line() {
    let cubic = CubicBez::new((0., 0.), (10., 0.), (20., 0.), (30., 0.));
    let mut result = BezPath::new();
    offset_cubic(cubic, 5., 1e-6, &mut result);
  }
}
