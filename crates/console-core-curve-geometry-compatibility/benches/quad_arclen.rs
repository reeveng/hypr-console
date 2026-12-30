//! Benchmarks of quadratic arclength approaches.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_curve_geometry::integration::{Accuracy, Estimate, integrate};
use console_core_never::Never;
use core::cmp::Ordering::{Equal, Greater, Less};
use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

use kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv, QuadBez};

fn quad_arclen_analytical(q: QuadBez) -> Result<f64, Never> {
  let d2 = q.p0.to_vec2() - 2.0 * q.p1.to_vec2() + q.p2.to_vec2();
  let a = d2.hypot2();
  let d1 = q.p1 - q.p0;
  let b = 2.0 * d2.dot(d1);
  let c = d1.hypot2();

  let sabc = (a + b + c).sqrt();
  let a2 = a.powf(-0.5);
  let a32 = a2.powi(3);
  let c2 = 2.0 * c.sqrt();
  let ba = b * a2;

  Ok(
    sabc
      + 0.25
        * (a2 * a2 * b * (2.0 * sabc - c2)
          + a32 * (4.0 * c * a - b * b) * (((2.0 * a + b) * a2 + 2.0 * sabc) / (ba + c2)).ln()),
  )
}

fn gauss_arclen_3(q: QuadBez) -> Result<f64, Never> {
  let v0 = (-0.492943519233745 * q.p0.to_vec2()
    + 0.430331482911935 * q.p1.to_vec2()
    + 0.0626120363218102 * q.p2.to_vec2())
  .hypot();
  let v1 = ((q.p2 - q.p0) * 0.4444444444444444).hypot();
  let v2 = (-0.0626120363218102 * q.p0.to_vec2() - 0.430331482911935 * q.p1.to_vec2()
    + 0.492943519233745 * q.p2.to_vec2())
  .hypot();
  Ok(v0 + v1 + v2)
}

fn estimate_3(q: QuadBez, Accuracy(accuracy): Accuracy<f64>) -> Result<Estimate<f64>, Never> {
  let pm = q.p0.midpoint(q.p2);
  let d1 = q.p1 - pm;
  let d = q.p2 - q.p0;
  let dhypot2 = d.hypot2();
  let x = 2.0 * d.dot(d1) / dhypot2;
  let y = 2.0 * d.cross(d1) / dhypot2;
  let lc = (q.p2 - q.p0).hypot();
  let lp = (q.p1 - q.p0).hypot() + (q.p2 - q.p1).hypot();
  let est_err = 0.06 * (lp - lc) * (x * x + y * y).powf(2.0);

  let Ok(length) = gauss_arclen_3(q);
  Ok(match est_err.partial_cmp(&accuracy) {
    Some(Less) => Estimate::Accept(length),
    Some(Equal | Greater) | None => Estimate::Refine(length),
  })
}

fn gauss_arclen_n(q: QuadBez, coeffs: &[(f64, f64)]) -> Result<f64, Never> {
  let d = q.deriv();
  Ok(
    coeffs
      .iter()
      .map(|(wi, xi)| wi * d.eval(0.5 * (xi + 1.0)).to_vec2().hypot())
      .sum::<f64>()
      * 0.5,
  )
}

fn gauss_arclen_7(q: QuadBez) -> Result<f64, Never> {
  gauss_arclen_n(
    q,
    &[
      (0.4179591836734694, 0.0000000000000000),
      (0.3818300505051189, 0.4058451513773972),
      (0.3818300505051189, -0.4058451513773972),
      (0.2797053914892766, -0.7415311855993945),
      (0.2797053914892766, 0.7415311855993945),
      (0.1294849661688697, -0.9491079123427585),
      (0.1294849661688697, 0.9491079123427585),
    ],
  )
}

fn gauss_arclen_24(q: QuadBez) -> Result<f64, Never> {
  gauss_arclen_n(
    q,
    &[
      (0.1279381953467522, -0.0640568928626056),
      (0.1279381953467522, 0.0640568928626056),
      (0.1258374563468283, -0.1911188674736163),
      (0.1258374563468283, 0.1911188674736163),
      (0.1216704729278034, -0.3150426796961634),
      (0.1216704729278034, 0.3150426796961634),
      (0.1155056680537256, -0.4337935076260451),
      (0.1155056680537256, 0.4337935076260451),
      (0.1074442701159656, -0.5454214713888396),
      (0.1074442701159656, 0.5454214713888396),
      (0.0976186521041139, -0.6480936519369755),
      (0.0976186521041139, 0.6480936519369755),
      (0.0861901615319533, -0.7401241915785544),
      (0.0861901615319533, 0.7401241915785544),
      (0.0733464814110803, -0.820001985973903),
      (0.0733464814110803, 0.820001985973903),
      (0.0592985849154368, -0.8864155270044011),
      (0.0592985849154368, 0.8864155270044011),
      (0.0442774388174198, -0.9382745520027328),
      (0.0442774388174198, 0.9382745520027328),
      (0.0285313886289337, -0.9747285559713095),
      (0.0285313886289337, 0.9747285559713095),
      (0.0123412297999872, -0.9951872199970213),
      (0.0123412297999872, 0.9951872199970213),
    ],
  )
}

fn estimate_7(q: QuadBez, Accuracy(accuracy): Accuracy<f64>) -> Result<Estimate<f64>, Never> {
  let pm = q.p0.midpoint(q.p2);
  let d1 = q.p1 - pm;
  let d = q.p2 - q.p0;
  let dhypot2 = d.hypot2();
  let x = 2.0 * d.dot(d1) / dhypot2;
  let y = 2.0 * d.cross(d1) / dhypot2;
  let lc = dhypot2.sqrt();
  let lp = (q.p1 - q.p0).hypot() + (q.p2 - q.p1).hypot();
  let est_err = 2.5e-2 * (lp - lc) * (x * x + y * y).powf(8.0).tanh();

  let Ok(length) = gauss_arclen_7(q);
  Ok(match est_err.partial_cmp(&accuracy) {
    Some(Less) => Estimate::Accept(length),
    Some(Equal | Greater) | None => Estimate::Refine(length),
  })
}

const ACCURACY: f64 = 1e-6;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "bench_quad_arclen preserves its signature because Criterion invokes this benchmark callback for its side effects and requires a unit return type"
  )
)]
fn bench_quad_arclen(cc: &mut Criterion) {
  let q = QuadBez::new((0.0, 0.0), (1.0, 0.0), (1.0, 1.0));

  cc.bench_function("quad_arclen_analytical", |b| {
    b.iter(|| {
      let Ok(result) = quad_arclen_analytical(black_box(q));
      result
    });
  });
  cc.bench_function("quad_arclen", |b| b.iter(|| black_box(q).arclen(ACCURACY)));
  cc.bench_function("quad_arclen_gauss3", |b| {
    b.iter(|| {
      let Ok(result) = integrate(
        black_box(q),
        Accuracy(ACCURACY),
        16,
        |c| c.subdivide(),
        estimate_3,
      );
      result
    });
  });
  cc.bench_function("quad_arclen_gauss7", |b| {
    b.iter(|| {
      let Ok(result) = integrate(
        black_box(q),
        Accuracy(ACCURACY),
        16,
        |c| c.subdivide(),
        estimate_7,
      );
      result
    });
  });
  cc.bench_function("quad_arclen_gauss3_one", |b| {
    b.iter(|| {
      let Ok(result) = gauss_arclen_3(black_box(q));
      result
    });
  });
  cc.bench_function("quad_arclen_gauss7_one", |b| {
    b.iter(|| {
      let Ok(result) = gauss_arclen_7(black_box(q));
      result
    });
  });
  cc.bench_function("quad_arclen_gauss24_one", |b| {
    b.iter(|| {
      let Ok(result) = gauss_arclen_24(black_box(q));
      result
    });
  });
}

criterion_group!(benches, bench_quad_arclen);
criterion_main!(benches);
