//! An implementation of cubic Bézier curve fitting based on a quartic
//! solver making signed area and moment match the source curve.
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_iteration::reject::*;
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

#[cfg(not(feature = "std"))]
use crate::common::FloatFuncs;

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
    #[must_use]
    fn intersect(&self, c: CubicBez) -> FixedVec<f64, 3> {
        let p1 = 3.0 * (c.p1 - c.p0);
        let p2 = 3.0 * c.p2.to_vec2() - 6.0 * c.p1.to_vec2() + 3.0 * c.p0.to_vec2();
        let p3 = (c.p3 - c.p0) - 3.0 * (c.p2 - c.p1);
        let c0 = (c.p0 - self.p).dot(self.tangent);
        let c1 = p1.dot(self.tangent);
        let c2 = p2.dot(self.tangent);
        let c3 = p3.dot(self.tangent);
        solve_cubic(c0, c1, c2, c3)
            .into_iter()
            .reject(|t| !(0.0..=1.0).contains(t))
            .collect()
    }
}

#[must_use]
pub fn fit_to_bezpath(source: &impl ParamCurveFit, accuracy: f64) -> BezPath {
    let mut path = BezPath::new();
    fit_to_bezpath_rec(source, 0.0..1.0, accuracy, &mut path);
    path
}



fn fit_to_bezpath_rec(
    source: &impl ParamCurveFit,
    range: Range<f64>,
    accuracy: f64,
    path: &mut BezPath,
) {
    let start = range.start;
    let end = range.end;
    let start_p = source.sample_pt_tangent(range.start, 1.0).p;
    let end_p = source.sample_pt_tangent(range.end, -1.0).p;

    if start_p.distance_squared(end_p) <= accuracy * accuracy {
        {
            match try_fit_line(source, accuracy, range, start_p, end_p) {
                Some((c, _)) => {
                    if path.is_empty() {
                        path.move_to(c.p0);
                    }

                    path.curve_to(c.p1, c.p2, c.p3);
                    return;
                },
                ::core::option::Option::None => {},
            };
        }
    }

    let t = if let Some(t) = source.break_cusp(start..end) {
        t
    } else if let Some((c, _)) = fit_to_cubic(source, start..end, accuracy) {
        if path.is_empty() {
            path.move_to(c.p0);
        }

        path.curve_to(c.p1, c.p2, c.p3);
        return;
    } else {


        0.5 * (start + end)
    };

    if <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&t, &start) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) || <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&t, &end) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) {

        let p1 = start_p.lerp(end_p, 1.0 / 3.0);
        let p2 = end_p.lerp(start_p, 1.0 / 3.0);

        if path.is_empty() {
            path.move_to(start_p);
        }

        path.curve_to(p1, p2, end_p);
        return;
    }

    fit_to_bezpath_rec(source, start..t, accuracy, path);
    fit_to_bezpath_rec(source, t..end, accuracy, path);
}

const N_SAMPLE: usize = 20;

struct CurveDist {
    samples: FixedVec<CurveFitSample, N_SAMPLE>,
    arcparams: FixedVec<f64, N_SAMPLE>,
    range: Range<f64>,
    spicy: bool,
}

impl CurveDist {
    #[must_use]
    fn from_curve(source: &impl ParamCurveFit, range: Range<f64>) -> Self {
        let step = (range.end - range.start) * (1.0 / N_SAMPLE.wrapping_add(1) as f64);
        let mut last_tan = None;
        let mut spicy = false;
        const SPICY_THRESH: f64 = 0.2;
        let mut samples = FixedVec::new();

        for i in 0..N_SAMPLE.wrapping_add(2) {
            let sample = source.sample_pt_tangent(range.start + i as f64 * step, 1.0);

            match last_tan {
                Some(last_tan_2) => {
                    let cross = sample.tangent.cross(last_tan_2);
                    let dot = sample.tangent.dot(last_tan_2);

                    if cross.abs() > SPICY_THRESH * dot.abs() {
                        spicy = true;
                    }
                },
                ::core::option::Option::None => {},
            }

            last_tan = Some(sample.tangent);

            if i > 0 && i < N_SAMPLE.wrapping_add(1) {
                samples.push(sample);
            }
        }

        CurveDist {
            samples,
            arcparams: FixedVec::default(),
            range,
            spicy,
        }
    }

    fn compute_arc_params(&mut self, source: &impl ParamCurveFit) {
        const N_SUBSAMPLE: usize = 10;
        let (start, end) = (self.range.start, self.range.end);
        let dt = (end - start) * (1.0 / N_SAMPLE.wrapping_add(1).wrapping_mul(N_SUBSAMPLE) as f64);
        let mut arclen = 0.0;

        for i in 0..N_SAMPLE.wrapping_add(1) {
            for j in 0..N_SUBSAMPLE {
                let t = start + dt * (i.wrapping_mul(N_SUBSAMPLE).wrapping_add(j) as f64 + 0.5);
                let (_, deriv) = source.sample_pt_deriv(t);
                arclen += deriv.hypot();
            }

            if i < N_SAMPLE {
                self.arcparams.push(arclen);
            }
        }

        let arclen_inv = arclen.recip();

        for x in &mut self.arcparams {
            *x *= arclen_inv;
        }
    }

    #[must_use]
    fn eval_arc(&self, c: CubicBez, acc2: f64) -> Option<f64> {

        const EPS: f64 = 1e-9;
        let c_arclen = c.arclen(EPS);
        let mut max_err2 = 0.0;

        for (sample, s) in self.samples.iter().zip(&self.arcparams) {
            let t = c.inv_arclen(c_arclen * s, EPS);
            let err = sample.p.distance_squared(c.eval(t));
            max_err2 = err.max(max_err2);

            if max_err2 > acc2 {
                return None;
            }
        }

        Some(max_err2)
    }

    #[must_use]
    fn eval_ray(&self, c: CubicBez, acc2: f64) -> Option<f64> {
        let mut max_err2 = 0.0;

        for sample in &self.samples {
            let mut best = acc2 + 1.0;

            for t in sample.intersect(c) {
                let err = sample.p.distance_squared(c.eval(t));
                best = best.min(err);
            }

            max_err2 = best.max(max_err2);

            if max_err2 > acc2 {
                return None;
            }
        }

        Some(max_err2)
    }

    fn eval_dist(&mut self, source: &impl ParamCurveFit, c: CubicBez, acc2: f64) -> Option<f64> {

        let ray_dist = self.eval_ray(c, acc2)?;

        if !self.spicy {
            return Some(ray_dist);
        }

        if self.arcparams.is_empty() {
            self.compute_arc_params(source);
        }

        self.eval_arc(c, acc2)
    }
}

const D_PENALTY_ELBOW: f64 = 0.65;
const D_PENALTY_SLOPE: f64 = 2.0;

#[must_use]
fn try_fit_line(
    source: &impl ParamCurveFit,
    accuracy: f64,
    range: Range<f64>,
    start: Point,
    end: Point,
) -> Option<(CubicBez, f64)> {
    let acc2 = accuracy * accuracy;
    let chord_l = Line::new(start, end);
    const SHORT_N: usize = 7;
    let mut max_err2 = 0.0;
    let dt = (range.end - range.start) / SHORT_N.wrapping_add(1) as f64;

    for i in 0..SHORT_N {
        let t = range.start + i.wrapping_add(1) as f64 * dt;
        let p = source.sample_pt_deriv(t).0;
        let err2 = chord_l.nearest(p, accuracy).distance_sq;

        if err2 > acc2 {

            return None;
        }

        max_err2 = err2.max(max_err2);
    }

    let p1 = start.lerp(end, 1.0 / 3.0);
    let p2 = end.lerp(start, 1.0 / 3.0);
    let c = CubicBez::new(start, p1, p2, end);
    Some((c, max_err2))
}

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

    if chord2 <= acc2 {

        return try_fit_line(source, accuracy, range, start.p, end.p);
    }

    let th = d.atan2();

    #[must_use]
    fn mod_2pi(th: f64) -> f64 {
        let th_scaled = th * core::f64::consts::FRAC_1_PI * 0.5;
        core::f64::consts::PI * 2.0 * (th_scaled - th_scaled.round())
    }

    let th0 = mod_2pi(start.tangent.atan2() - th);
    let th1 = mod_2pi(th - end.tangent.atan2());

    let (mut area, mut x, mut y) = source.moment_integrals(range.clone());
    let (x0, y0) = (start.p.x, start.p.y);
    let (dx, dy) = (d.x, d.y);

    area -= dx * (y0 + 0.5 * dy);




    let dy_3 = dy * (1. / 3.);
    x -= dx * (x0 * y0 + 0.5 * (x0 * dy + y0 * dx) + dy_3 * dx);
    y -= dx * (y0 * y0 + y0 * dy + dy_3 * dy);

    x -= x0 * area;
    y = 0.5 * y - y0 * area;

    let moment = d.x * x + d.y * y;




    let chord2_inv = chord2.recip();
    let unit_area = area * chord2_inv;
    let mx = moment * chord2_inv.powi(2);


    let chord = chord2.sqrt();
    let aff = Affine::translate(start.p.to_vec2()) * Affine::rotate(th) * Affine::scale(chord);
    let mut curve_dist = CurveDist::from_curve(source, range);
    let mut best_c = None;
    let mut best_err2 = None;

    for (cand, d0, d1) in cubic_fit(self::CubicFitArguments { th0, th1, area: unit_area, mx }) {
        let c = aff * cand;

        {
            match curve_dist.eval_dist(source, c, acc2) {
                Some(err2) => {
                    #[must_use]
                    fn scale_f(d: f64) -> f64 {
                        1.0 + (d - D_PENALTY_ELBOW).max(0.0) * D_PENALTY_SLOPE
                    }

                    let scale = scale_f(d0).max(scale_f(d1)).powi(2);
                    let err2_2 = err2 * scale;

                    if err2_2 < acc2 && match best_err2.map(|best| err2_2 < best) {
                        ::core::option::Option::Some(explicit_present) => explicit_present,
                        ::core::option::Option::None => true,
                    } {
                        best_c = Some(c);
                        best_err2 = Some(err2_2);
                    }
                },
                ::core::option::Option::None => {},
            };
        }
    }

    match (best_c, best_err2) {
        (Some(c), Some(err2)) => Some((c, err2)),
        _ => None,
    }
}

#[must_use]
fn cubic_fit(CubicFitArguments { th0, th1, area, mx }: CubicFitArguments) -> FixedVec<(CubicBez, f64, f64), 4> {


    let (s0, c0) = th0.sin_cos();
    let (s1, c1) = th1.sin_cos();
    let a4 = -9.
        * c0
        * (((2. * s1 * c1 * c0 + s0 * (2. * c1 * c1 - 1.)) * c0 - 2. * s1 * c1) * c0
            - c1 * c1 * s0);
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


    let mut roots = FixedVec::<f64, 4>::new();
    const EPS: f64 = 1e-12;

    if a4.abs() > EPS {
        let a = a3 / a4;
        let b = a2 / a4;
        let c = a1 / a4;
        let d = a0 / a4;

        {
            match factor_quartic_inner(a, b, c, d, false) {
                Some(quads) => {
                    for (qc1, qc0) in quads {
                        let qroots = solve_quadratic(qc0, qc1, 1.0);

                        if qroots.is_empty() {

                            roots.push(-0.5 * qc1);
                        } else {
                            roots.extend(qroots);
                        }
                    }
                },
                ::core::option::Option::None => {},
            };
        }
    } else if a3.abs() > EPS {
        roots.extend(solve_cubic(a0, a1, a2, a3));
    } else if a2.abs() > EPS || a1.abs() > EPS || a0.abs() > EPS {
        roots.extend(solve_quadratic(a0, a1, a2));
    } else {
        return [(
            CubicBez::new((0.0, 0.0), (1. / 3., 0.0), (2. / 3., 0.0), (1., 0.0)),
            1f64 / 3.,
            1f64 / 3.,
        )]
        .into_iter()
        .collect();
    }

    let s01 = s0 * c1 + s1 * c0;
    roots
        .iter()
        .flat_map(|&d0| {
            let (d0_2, d1) = if d0 > 0.0 {
                let d1 = (d0 * s0 - area * (10. / 3.)) / (0.5 * d0 * s01 - s1);

                if d1 > 0.0 { (d0, d1) } else { (s1 / s01, 0.0) }
            } else {
                (0.0, s0 / s01)
            };

            if d0_2 >= 0.0 && d1 >= 0.0 {
                Some((
                    CubicBez::new(
                        (0.0, 0.0),
                        (d0_2 * c0, d0_2 * s0),
                        (1.0 - d1 * c1, d1 * s1),
                        (1.0, 0.0),
                    ),
                    d0_2,
                    d1,
                ))
            } else {
                None
            }
        })
        .collect()
}

struct CubicFitArguments {
    th0: f64,
    th1: f64,
    area: f64,
    mx: f64,
}

#[must_use]
pub fn fit_to_bezpath_opt(source: &impl ParamCurveFit, accuracy: f64) -> BezPath {
    let mut cusps = Vec::new();
    let mut path = BezPath::new();
    let mut t0 = 0.0;

    loop {
        let t1 = match cusps.last().copied() {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 1.0,
        };

        match fit_to_bezpath_opt_inner(source, accuracy, t0..t1, &mut path) {
            Some(t) => cusps.push(t),
            None => match cusps.pop() {
                Some(t) => t0 = t,
                None => break,
            },
        }
    }

    path
}

fn fit_to_bezpath_opt_inner(
    source: &impl ParamCurveFit,
    accuracy: f64,
    range: Range<f64>,
    path: &mut BezPath,
) -> Option<f64> {
    match source.break_cusp(range.clone()) {
        Some(t) => {
            return Some(t);
        },
        ::core::option::Option::None => {},
    }

    let err;

    if let Some((c, err2)) = fit_to_cubic(source, range.clone(), accuracy) {
        err = err2.sqrt();

        if err < accuracy {
            if ::core::matches!(::core::primitive::f64::classify(range.start), ::core::num::FpCategory::Zero) {
                path.move_to(c.p0);
            }

            path.curve_to(c.p1, c.p2, c.p3);
            return None;
        }
    } else {
        err = 2.0 * accuracy;
    }

    let (mut t0, t1) = (range.start, range.end);
    let mut n = 0;
    let last_err;

    loop {
        n = ::core::primitive::usize::wrapping_add(n, 1);

        match fit_opt_segment(source, accuracy, t0..t1) {
            FitResult::ParamVal(t) => t0 = t,
            FitResult::SegmentError(err_2) => {
                last_err = err_2;
                break;
            }
            FitResult::CuspFound(t) => return Some(t),
        }
    }

    t0 = range.start;
    const EPS: f64 = 1e-9;
    let f = |x| fit_opt_err_delta(source, self::FitOptErrDeltaArguments { accuracy: x, limit: accuracy }, t0..t1, n);
    let k1 = 0.2 / accuracy;
    let ya = -err;
    let yb = accuracy - last_err;
    let (_, x) = match solve_itp_fallible(f, 0.0, accuracy, EPS, 1, k1, ya, yb) {
        Ok(x) => x,
        Err(t) => return Some(t),
    };

    let path_len = path.elements().len();

    for i in 0..n {
        let t1_3 = if i < ::core::primitive::usize::wrapping_sub(n, 1) {
            match fit_opt_segment(source, x, t0..range.end) {
                FitResult::ParamVal(t1_2) => t1_2,
                FitResult::SegmentError(_) => range.end,
                FitResult::CuspFound(t) => {
                    path.truncate(path_len);
                    return Some(t);
                }
            }
        } else {
            range.end
        };
        let (c, _) = fit_to_cubic(source, t0..t1_3, accuracy).unwrap();

        if i == 0 && ::core::matches!(::core::primitive::f64::classify(range.start), ::core::num::FpCategory::Zero) {
            path.move_to(c.p0);
        }

        path.curve_to(c.p1, c.p2, c.p3);
        t0 = t1_3;

        if <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&t0, &range.end) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) {

            break;
        }
    }

    None
}

#[must_use]
fn measure_one_seg(source: &impl ParamCurveFit, range: Range<f64>, limit: f64) -> Option<f64> {
    fit_to_cubic(source, range, limit).map(|(_, err2)| err2.sqrt())
}

enum FitResult {
    ParamVal(f64),
    SegmentError(f64),
    CuspFound(f64),
}

#[must_use]
fn fit_opt_segment(source: &impl ParamCurveFit, accuracy: f64, range: Range<f64>) -> FitResult {
    match source.break_cusp(range.clone()) {
        Some(t) => {
            return FitResult::CuspFound(t);
        },
        ::core::option::Option::None => {},
    }

    let missing_err = accuracy * 2.0;
    let err = match measure_one_seg(source, range.clone(), accuracy) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => missing_err,
    };

    if err <= accuracy {
        return FitResult::SegmentError(err);
    }

    let (t0, t1) = (range.start, range.end);
    let f = |x| {
        match source.break_cusp(range.clone()) {
            Some(t) => {
                return Err(t);
            },
            ::core::option::Option::None => {},
        }

        let err_2 = match measure_one_seg(source, t0..x, accuracy) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => missing_err,
        };
        Ok(err_2 - accuracy)
    };
    const EPS: f64 = 1e-9;
    let k1 = 2.0 / (t1 - t0);

    match solve_itp_fallible(f, t0, t1, EPS, 1, k1, -accuracy, err - accuracy) {
        Ok((t1_2, _)) => FitResult::ParamVal(t1_2),
        Err(t) => FitResult::CuspFound(t),
    }
}



fn fit_opt_err_delta(
    source: &impl ParamCurveFit,
    FitOptErrDeltaArguments { accuracy, limit }: FitOptErrDeltaArguments,
    range: Range<f64>,
    n: usize,
) -> Result<f64, f64> {
    let (mut t0, t1) = (range.start, range.end);

    for _ in 0..(::core::num::Wrapping(n) - ::core::num::Wrapping(1)).0 {
        t0 = match fit_opt_segment(source, accuracy, t0..t1) {
            FitResult::ParamVal(t0_2) => t0_2,


            FitResult::SegmentError(_) => return Ok(accuracy),
            FitResult::CuspFound(t) => return Err(t),
        }
    }

    let err = measure_one_seg(source, t0..t1, limit).unwrap_or(accuracy * 2.0);
    Ok(accuracy - err)
}

struct FitOptErrDeltaArguments {
    accuracy: f64,
    limit: f64,
}
