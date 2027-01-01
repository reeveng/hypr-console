//! A test program to plot the error of arclength approximation.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_curve_geometry::integration::{Accuracy, Estimate, integrate};
use console_core_never::Never;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use core::cmp::Ordering::{Equal, Greater, Less};
use kurbo::common::{GAUSS_LEGENDRE_COEFFS_5, GAUSS_LEGENDRE_COEFFS_7, GAUSS_LEGENDRE_COEFFS_24};
use kurbo::{ParamCurve, ParamCurveDeriv, QuadBez};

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

fn gauss_arclen_7(q: QuadBez) -> Result<f64, Never> {
  Ok(q.gauss_arclen(GAUSS_LEGENDRE_COEFFS_7))
}

fn estimate_7(q: QuadBez, Accuracy(accuracy): Accuracy<f64>) -> Result<Estimate<f64>, Never> {
  let pm = q.p0.midpoint(q.p2);
  let d1 = q.p1 - pm;
  let d = q.p2 - q.p0;
  let dhypot2 = d.hypot2();
  let x = 2.0 * d.dot(d1) / dhypot2;
  let y = 2.0 * d.cross(d1) / dhypot2;
  let lc = (q.p2 - q.p0).hypot();
  let lp = (q.p1 - q.p0).hypot() + (q.p2 - q.p1).hypot();
  let est_err = 2.5e-2 * (lp - lc) * (x * x + y * y).powf(8.0).tanh();

  let Ok(length) = gauss_arclen_7(q);
  Ok(match est_err.partial_cmp(&accuracy) {
    Some(Less) => Estimate::Accept(length),
    Some(Equal | Greater) | None => Estimate::Refine(length),
  })
}

fn quad_arclen_analytical(q: QuadBez) -> Result<f64, Never> {
  let d2 = q.p0.to_vec2() - 2.0 * q.p1.to_vec2() + q.p2.to_vec2();
  let a = d2.hypot2();
  let d1 = q.p1 - q.p0;
  let c = d1.hypot2();

  match a.partial_cmp(&(5e-4 * c)) {
    Some(Less) => return gauss_arclen_3(q),
    Some(Equal | Greater) | None => {}
  }

  let b = 2.0 * d2.dot(d1);

  let sabc = (a + b + c).sqrt();
  let a2 = a.powf(-0.5);
  let a32 = a2.powi(3);
  let c2 = 2.0 * c.sqrt();
  let ba_c2 = b * a2 + c2;

  let v0 = 0.25 * a2 * a2 * b * (2.0 * sabc - c2) + sabc;

  Ok(match ba_c2.partial_cmp(&1e-13) {
    Some(Less) => v0,
    Some(Equal | Greater) | None => {
      v0 + 0.25 * a32 * (4.0 * c * a - b * b) * (((2.0 * a + b) * a2 + 2.0 * sabc) / ba_c2).ln()
    }
  })
}

fn calc_l0(q: QuadBez) -> Result<f64, Never> {
  let lc = (q.p2 - q.p0).hypot();
  let lp = (q.p1 - q.p0).hypot() + (q.p2 - q.p1).hypot();
  Ok((2.0 / 3.0) * lc + (1.0 / 3.0) * lp)
}

fn run_simple() -> Result<(), Never> {
  let q = QuadBez::new((0.0, 0.0), (0.0, 0.5), (1.0, 1.0));
  let Ok(true_len) = quad_arclen_analytical(q);

  for i in 1..20 {
    let n = 1_u32.wrapping_shl(i);
    let Ok(start) = SystemMonotonicClock::observe();
    let mut est = 0.0;
    let mut last = q.start();
    let dt = f64::from(n).recip();

    for j in 1..=n {
      let p = q.eval(f64::from(j) * dt);
      est += (p - last).hypot();
      last = p;
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
    println!("{} {}", elapsed.as_secs_f64(), true_len - est);
  }

  Ok(())
}

type Measure = fn(QuadBez) -> Result<f64, Never>;

fn plot(measure: Measure, depth: u8) -> Result<(), Never> {
  for i in 0..=400 {
    let x = 2.0 * f64::from(i) * 400.0_f64.recip();

    for j in 0..=400 {
      let y = 2.0 * f64::from(j) * 400.0_f64.recip();
      let q = QuadBez::new((-1.0, 0.0), (x, y), (1.0, 0.0));
      let Ok(reference) = integrate(q, Accuracy(1e-15), 22, |c| c.subdivide(), estimate_7);
      let Ok(est) = integrate(
        q,
        Accuracy(0.0),
        depth,
        |c| c.subdivide(),
        |c, _| measure(c).map(Estimate::Refine),
      );
      println!("{} {} {}", x, y, ((est - reference).abs() + 1e-18).log10());
    }

    println!();
  }

  Ok(())
}

fn method(arg: &str) -> Result<Option<Measure>, Never> {
  let methods: [(&str, Measure); 5] = [
    ("gauss3", gauss_arclen_3),
    ("gauss5", |q| Ok(q.gauss_arclen(GAUSS_LEGENDRE_COEFFS_5))),
    ("gauss7", gauss_arclen_7),
    ("gauss24", |q| Ok(q.gauss_arclen(GAUSS_LEGENDRE_COEFFS_24))),
    ("l0", calc_l0),
  ];
  Ok(
    methods
      .into_iter()
      .find_map(|(name, f)| (name == arg).then_some(f)),
  )
}

fn main() -> Result<(), std::num::ParseIntError> {
  let mut depth = 0;
  let mut measure: Measure = quad_arclen_analytical;

  for arg in std::env::args().skip(1) {
    let Ok(selected) = method(&arg);

    match (arg.as_str(), selected) {
      ("simple", _) => {
        let Ok(()) = run_simple();
        return Ok(());
      }
      (_, Some(f)) => measure = f,
      (name, None) => {
        let requested = name.parse::<u8>()?;
        depth = requested;
      }
    }
  }

  let Ok(()) = plot(measure, depth);
  Ok(())
}
