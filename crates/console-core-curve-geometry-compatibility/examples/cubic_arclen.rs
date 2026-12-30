//! Research testbed for arclengths of cubic Bézier segments.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_curve_geometry::integration::{Accuracy, Estimate, integrate};
use console_core_never::Never;
use core::cmp::Ordering::{Equal, Greater, Less};
use kurbo::common::GAUSS_LEGENDRE_COEFFS_9;
use kurbo::{CubicBez, ParamCurve, ParamCurveCurvature, ParamCurveDeriv, Point};

fn cubic_errnorm(c: CubicBez) -> Result<f64, Never> {
  let d = c.deriv().deriv();
  let dd = d.end() - d.start();
  Ok(d.start().to_vec2().hypot2() + d.start().to_vec2().dot(dd) + dd.hypot2() * (1.0 / 3.0))
}

fn est_gauss9_error(c: CubicBez) -> Result<f64, Never> {
  let lc = (c.p3 - c.p0).hypot();
  let lp = (c.p1 - c.p0).hypot() + (c.p2 - c.p1).hypot() + (c.p3 - c.p2).hypot();

  Ok(
    1e-10
      * (2.0 * {
        let Ok(result) = cubic_errnorm(c);
        result
      } / lc.powi(2))
      .powi(8)
      * lp,
  )
}

fn est_max_curvature(c: CubicBez) -> Result<f64, Never> {
  let mut max: f64 = 0.0;

  for i in 0..=100 {
    let k = c.curvature(f64::from(i) * 0.01).abs();
    max = max.max(k);
  }

  Ok(max)
}

fn est_gauss9_error_3(c: CubicBez) -> Result<f64, Never> {
  let lc = (c.p3 - c.p0).hypot();
  let lp = (c.p1 - c.p0).hypot() + (c.p2 - c.p1).hypot() + (c.p3 - c.p2).hypot();
  let pc_err = (lp - lc) * 0.02;
  let ks = {
    let Ok(result) = est_max_curvature(c);
    result
  } * lp;
  let est = ks.powi(3) * lp * 5e-8;

  Ok(est.min(pc_err))
}

fn estimate(c: CubicBez, Accuracy(accuracy): Accuracy<f64>) -> Result<Estimate<f64>, Never> {
  let Ok(error) = est_gauss9_error(c);
  let length = c.gauss_arclen(GAUSS_LEGENDRE_COEFFS_9);
  Ok(match error.partial_cmp(&accuracy) {
    Some(Less) => Estimate::Accept(length),
    Some(Equal | Greater) | None => Estimate::Refine(length),
  })
}

mod samples;

fn main() {
  let mut samples = samples::Samples::default();

  for _ in 0..10_000 {
    let Ok(points) = samples.points();
    let [a, b, c, d] = points.map(Point::from);
    let c_2 = CubicBez::new(a, b, c, d);
    let Ok(t) = samples.next_value();
    let c_3 = c_2.subsegment(0.0..t);

    let Ok(reference) = integrate(
      c_3,
      Accuracy(1e-15),
      16,
      |segment| segment.subdivide(),
      estimate,
    );

    let est = c_3.gauss_arclen(GAUSS_LEGENDRE_COEFFS_9);
    let Ok(est_err) = est_gauss9_error_3(c_3);
    let err = (reference - est).abs();
    println!("{est_err} {err}");
  }
}
