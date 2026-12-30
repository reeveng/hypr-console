//! Test case that demonstrates quadratic/quadratic intersection using
//! new quartic solver.
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_fixed_capacity_vectors::FixedVec;
use kurbo::{ParamCurve, Point, QuadBez, Shape, common::solve_quartic};
mod samples;

struct ImplicitQuad<T> {
  x2: T,
  xy: T,
  y2: T,
  x: T,
  y: T,
  c: T,
}

impl ImplicitQuad<f64> {
  fn from_quad(q: QuadBez) -> Result<Self, console_core_never::Never> {
    let (ax, ay) = (q.p0.x, q.p0.y);
    let (bx, by) = (q.p1.x, q.p1.y);
    let (cx, cy) = (q.p2.x, q.p2.y);
    let (u0, u1, u2) = (by - cy, cx - bx, bx * cy - by * cx);
    let (v0, v1, v2) = (cy - ay, ax - cx, cx * ay - cy * ax);
    let (w0, w1, w2) = (ay - by, bx - ax, ax * by - ay * bx);
    Ok(Self {
      x2: 4. * u0 * w0 - v0 * v0,
      xy: 4. * (u0 * w1 + u1 * w0) - 2. * v0 * v1,
      y2: 4. * u1 * w1 - v1 * v1,
      x: 4. * (u0 * w2 + u2 * w0) - 2. * v0 * v2,
      y: 4. * (u1 * w2 + u2 * w1) - 2. * v1 * v2,
      c: 4. * u2 * w2 - v2 * v2,
    })
  }

  #[must_use]
  fn eval(&self, [x, y]: [f64; 2]) -> Result<f64, console_core_never::Never> {
    Ok(self.x2 * x * x + self.xy * x * y + self.y2 * y * y + self.x * x + self.y * y + self.c)
  }
}

fn intersect_quads(
  q0: QuadBez,
  q1: QuadBez,
) -> Result<FixedVec<f64, 4>, console_core_never::Never> {
  let Ok(iq) = ImplicitQuad::from_quad(q0);
  let c = q1.p0.to_vec2();
  let b = (q1.p1 - q1.p0) * 2.0;
  let a = c - q1.p1.to_vec2() * 2.0 + q1.p2.to_vec2();
  let Ok(c0) = iq.eval([c.x, c.y]);
  let c1 = iq.x * b.x
    + iq.y * b.y
    + 2. * iq.x2 * (b.x * c.x)
    + 2. * iq.y2 * (b.y * c.y)
    + iq.xy * (b.x * c.y + b.y * c.x);
  let xy = b.x * b.y;
  let c2 = iq.x * a.x
    + iq.y * a.y
    + iq.x2 * (2. * a.x * c.x + b.x * b.x)
    + iq.xy * (a.x * c.y + xy + a.y * c.x)
    + iq.y2 * (2. * a.y * c.y + b.y * b.y);
  let c3 = iq.x2 * 2. * a.x * b.x + iq.xy * (a.x * b.y + b.x * a.y) + iq.y2 * 2. * a.y * b.y;
  let c4 = iq.x2 * a.x * a.x + iq.xy * a.x * a.y + iq.y2 * a.y * a.y;
  let ts = solve_quartic(c0, c1, c2, c3, c4);
  println!("ts: {ts:?}");
  Ok(ts)
}

fn curve(samples: &mut samples::Samples) -> Result<QuadBez, console_core_never::Never> {
  let Ok(points) = samples.points();
  let [a, b, c] = points.map(|(x, y)| Point::new(x * 500., y * 500.));
  Ok(QuadBez::new(a, b, c))
}

fn main() {
  use console_core_iteration::Reject;
  let mut samples = samples::Samples::default();
  let Ok(q0) = curve(&mut samples);
  let Ok(q1) = curve(&mut samples);
  println!(
    "  <path d='{}' stroke='#000' fill='none' />",
    q0.to_path(1e-9).to_svg()
  );
  println!(
    "  <path d='{}' stroke='#008' fill='none' />",
    q1.to_path(1e-9).to_svg()
  );

  let Ok(roots) = intersect_quads(q0, q1);

  for t in roots.into_iter().reject(|t| !(0.0..=1.0).contains(t)) {
    let p = q1.eval(t);
    println!("  <circle cx='{}' cy='{}' r='3' />", p.x, p.y);
  }
}
