//! The boundary integral for a cubic has degree at most 11 (three factors of
//! degree 3 and a derivative of degree 2). Six Gauss-Legendre nodes therefore
//! integrate all five moments exactly up to floating point rounding.
//!
//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

use crate::{ParamCurve, ParamCurveDeriv, PathEl, Point, common::GAUSS_LEGENDRE_COEFFS_6};

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Moments coordinates and curve parameters as f64"
  )
)]
#[derive(Debug, Default, Copy, Clone)]
pub struct Moments {
  pub moment_x: f64,
  pub moment_y: f64,
  pub moment_xx: f64,
  pub moment_xy: f64,
  pub moment_yy: f64,
}

impl core::ops::Add<Self> for Moments {
  type Output = Self;

  fn add(self, rhs: Self) -> Self::Output {
    Self {
      moment_x: self.moment_x + rhs.moment_x,
      moment_y: self.moment_y + rhs.moment_y,
      moment_xx: self.moment_xx + rhs.moment_xx,
      moment_xy: self.moment_xy + rhs.moment_xy,
      moment_yy: self.moment_yy + rhs.moment_yy,
    }
  }
}

impl Moments {
  fn handle_line(&mut self, p0: Point, p1: Point) -> Result<(), console_core_never::Never> {
    let (x0, y0) = (p0.x, p0.y);
    let (x1, y1) = (p1.x, p1.y);
    let r0 = x1 * y0;
    let r1 = x1 * y1;
    let r2 = x1.powi(2);
    let r3 = r2 * y1;
    let r4 = y0 - y1;
    let r5 = r4 * x0;
    let r6 = x0.powi(2);
    let r7 = 2.0 * y0;
    let r8 = y0.powi(2);
    let r9 = y1.powi(2);
    let r10 = x1.powi(3);
    let r11 = y0.powi(3);
    let r12 = y1.powi(3);
    self.moment_x += -r2 * y0 / 6.0 - r3 / 3.0 - r5 * x1 / 6.0 + r6 * (r7 + y1) / 6.0;
    self.moment_y +=
      -r0 * y1 / 6.0 - r8 * x1 / 6.0 - r9 * x1 / 6.0 + x0 * (r8 + r9 + y0 * y1) / 6.0;
    self.moment_xx += -r10 * y0 / 12.0 - r10 * y1 / 4.0 - r2 * r5 / 12.0 - r4 * r6 * x1 / 12.0
      + x0.powi(3) * (3.0 * y0 + y1) / 12.0;
    self.moment_xy += -r2 * r8 / 24.0 - r2 * r9 / 8.0 - r3 * r7 / 24.0
      + r6 * (r7 * y1 + 3.0 * r8 + r9) / 24.0
      - x0 * x1 * (r8 - r9) / 12.0;
    self.moment_yy += -r0 * r9 / 12.0 - r1 * r8 / 12.0 - r11 * x1 / 12.0 - r12 * x1 / 12.0
      + x0 * (r11 + r12 + r8 * y1 + r9 * y0) / 12.0;
    Ok(())
  }

  fn integrate<C>(&mut self, curve: C) -> Result<(), console_core_never::Never>
  where
    C: ParamCurve + ParamCurveDeriv,
  {
    let derivative = curve.deriv();

    for &(weight, node) in GAUSS_LEGENDRE_COEFFS_6 {
      let t = (node + 1.0) * 0.5;
      let p = curve.eval(t);
      let dx = derivative.eval(t).x * weight * 0.5;
      let strip = -dx * p.y;
      self.moment_x += strip * p.x;
      self.moment_y += strip * p.y * 0.5;
      self.moment_xx += strip * p.x * p.x;
      self.moment_xy += strip * p.x * p.y * 0.5;
      self.moment_yy += strip * p.y * p.y / 3.0;
    }

    Ok(())
  }
}

pub trait ParamCurveMoments<'a> {
  fn moments(&'a self) -> Moments;
}

impl<'a, T: 'a> ParamCurveMoments<'a> for T
where
  &'a T: IntoIterator<Item = PathEl>,
{
  fn moments(&'a self) -> Moments {
    let mut moments = Moments::default();

    for segment in crate::segments(self) {
      let Ok(()) = match segment {
        crate::PathSeg::Line(line) => moments.handle_line(line.p0, line.p1),
        crate::PathSeg::Quad(q) => moments.integrate(q),
        crate::PathSeg::Cubic(c) => moments.integrate(c),
      };
    }

    moments
  }
}

#[cfg(test)]
mod tests {
  use crate::BezPath;
  use alloc::vec;

  use super::*;

  #[test]
  fn polynomial_boundary_moments() {
    for (element, k) in [
      (PathEl::QuadTo(Point::new(0.5, 0.), Point::new(1., 1.)), 2.0),
      (
        PathEl::CurveTo(
          Point::new(1. / 3., 0.),
          Point::new(2. / 3., 0.),
          Point::new(1., 1.),
        ),
        3.0,
      ),
    ] {
      let path = BezPath::from_vec(vec![PathEl::MoveTo(Point::ORIGIN), element]);
      let m = path.moments();
      assert!((m.moment_x + 1.0 / (k + 2.0)).abs() < 1e-14);
      assert!((m.moment_y + 0.5 / (2.0 * k + 1.0)).abs() < 1e-14);
      assert!((m.moment_xx + 1.0 / (k + 3.0)).abs() < 1e-14);
      assert!((m.moment_xy + 0.5 / (2.0 * k + 2.0)).abs() < 1e-14);
      assert!((m.moment_yy + 1.0 / (3.0 * (3.0 * k + 1.0))).abs() < 1e-14);
    }
  }

  #[test]
  fn test_moments() {
    let path = BezPath::from_vec(vec![
      PathEl::MoveTo(Point::new(0.0, 0.0)),
      PathEl::LineTo(Point::new(1.0, 0.0)),
      PathEl::LineTo(Point::new(1.0, 1.0)),
      PathEl::LineTo(Point::new(0.0, 1.0)),
      PathEl::ClosePath,
    ]);
    let moments = path.moments();
    assert!((moments.moment_x - 0.5).abs() < 1e-8);
    assert!((moments.moment_y - 0.5).abs() < 1e-8);
    assert!((moments.moment_xx - 0.3333333333333333).abs() < 1e-8);
    assert!((moments.moment_xy - 0.25).abs() < 1e-8);
    assert!((moments.moment_yy - 0.3333333333333333).abs() < 1e-8);
  }
}
