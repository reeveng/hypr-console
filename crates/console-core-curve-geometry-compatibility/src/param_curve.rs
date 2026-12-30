//! A trait for curves parameterized by a scalar.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::cmp::Ordering::{Equal, Greater, Less};
use core::ops::Range;

use console_core_fixed_capacity_vectors::FixedVec;

use crate::{Point, Rect, common};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

pub const DEFAULT_ACCURACY: f64 = 1e-6;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ParamCurve preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurve coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurve: Sized {
  fn eval(&self, t: f64) -> Point;

  fn subsegment(&self, range: Range<f64>) -> Self;

  #[inline]
  #[must_use]
  fn subdivide(&self) -> (Self, Self) {
    (self.subsegment(0.0..0.5), self.subsegment(0.5..1.0))
  }

  #[must_use]
  fn start(&self) -> Point {
    self.eval(0.0)
  }

  #[must_use]
  fn end(&self) -> Point {
    self.eval(1.0)
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ParamCurveDeriv preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurveDeriv coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurveDeriv {
  type DerivResult: ParamCurve;

  fn deriv(&self) -> Self::DerivResult;

  #[inline]
  #[must_use]
  fn gauss_arclen(&self, coeffs: &[(f64, f64)]) -> f64 {
    let d = self.deriv();
    coeffs
      .iter()
      .map(|(wi, xi)| wi * d.eval(0.5 * (xi + 1.0)).to_vec2().hypot())
      .sum::<f64>()
      * 0.5
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ParamCurveArclen preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call ParamCurveArclen with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurveArclen coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurveArclen: ParamCurve {
  fn arclen(&self, accuracy: f64) -> f64;

  #[must_use]
  fn inv_arclen(&self, arclen: f64, accuracy: f64) -> f64 {
    let total_arclen = self.arclen(accuracy);

    match (arclen <= 0.0, arclen >= total_arclen) {
      (true, _) => return 0.0,
      (false, true) => return 1.0,
      (false, false) => {}
    }

    let mut t_last = 0.0;
    let mut arclen_last = 0.0;
    let epsilon = accuracy / total_arclen;
    let n = 1.0 - epsilon.log2().ceil().min(0.0);
    let inner_accuracy = accuracy / n;
    let f = move |t: f64| {
      let (range, dir) = match t.partial_cmp(&t_last) {
        Some(Greater) => (t_last..t, 1.0),
        Some(Less | Equal) | None => (t..t_last, -1.0),
      };
      let arc = self.subsegment(range).arclen(inner_accuracy);
      arclen_last += arc * dir;
      t_last = t;
      arclen_last - arclen
    };
    common::solve_itp(f, 0.0, 1.0, epsilon, 1, 0.2, -arclen, total_arclen - arclen)
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurveArea coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurveArea {
  fn signed_area(&self) -> f64;
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Nearest coordinates and curve parameters as f64"
  )
)]
#[derive(Debug, Clone, Copy)]
pub struct Nearest {
  pub distance_sq: f64,
  pub t: f64,
}

impl Nearest {
  pub(crate) fn on_curve(
    curve: &impl ParamCurve,
    point: Point,
    roots: impl Iterator<Item = f64>,
  ) -> Result<Self, console_core_never::Never> {
    use console_core_iteration::Reject;
    let interior = roots
      .reject(|t| !(0.0..=1.0).contains(t))
      .map(|t| (t, curve.eval(t)));
    let mut best = Self {
      t: 0.0,
      distance_sq: f64::INFINITY,
    };

    for (t, sample) in interior.chain([(0.0, curve.start()), (1.0, curve.end())]) {
      let distance_sq = (sample - point).hypot2();

      match distance_sq.partial_cmp(&best.distance_sq) {
        Some(Less) => best = Self { distance_sq, t },
        Some(Greater | Equal) | None => {}
      }
    }

    Ok(best)
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurveNearest coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurveNearest {
  fn nearest(&self, p: Point, accuracy: f64) -> Nearest;
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ParamCurveCurvature preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply ParamCurveCurvature coordinates and curve parameters as f64"
  )
)]
pub trait ParamCurveCurvature: ParamCurveDeriv
where
  Self::DerivResult: ParamCurveDeriv,
{
  #[inline]
  #[must_use]
  fn curvature(&self, t: f64) -> f64 {
    let deriv = self.deriv();
    let deriv2 = deriv.deriv();
    let d = deriv.eval(t).to_vec2();
    let d2 = deriv2.eval(t).to_vec2();

    d2.cross(d) * d.hypot2().powf(-1.5)
  }
}

pub const MAX_EXTREMA: console_core_application_programming_interface_compatibility::NativeSize =
  4;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "ParamCurveExtrema preserves its signature because Kurbo clients use its return values directly"
  )
)]
pub trait ParamCurveExtrema: ParamCurve {
  fn extrema(&self) -> FixedVec<f64, MAX_EXTREMA>;

  #[must_use]
  fn extrema_ranges(&self) -> FixedVec<Range<f64>, { MAX_EXTREMA + 1 }> {
    let mut result = FixedVec::new();
    let mut t0 = 0.0;

    for t in self.extrema() {
      result.push(t0..t);
      t0 = t;
    }

    result.push(t0..1.0);
    result
  }

  #[must_use]
  fn bounding_box(&self) -> Rect {
    let mut bbox = Rect::from_points(self.start(), self.end());

    for t in self.extrema() {
      bbox = bbox.union_pt(self.eval(t));
    }

    bbox
  }
}
