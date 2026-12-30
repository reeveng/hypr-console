//! Copyright 2026 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{
  Affine, Arc, BezPath, CubicBez, Join, ParamCurve, ParamCurveDeriv, PathEl, PathSeg, Point,
  QuadBez, Shape, Vec2, bezpath::close_subpaths, segments,
};
use core::cmp::Ordering::{Equal, Greater, Less};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Diagonal2 coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Diagonal2 {
  pub xx: f64,
  pub yy: f64,
}

struct ExpandCtx<T> {
  expand: Diagonal2,
  join: Join,
  miter_limit: T,
  tolerance: T,
  result: BezPath,
  first_n: Option<Vec2>,
  first_tan: Vec2,
  last_pt: Point,
  last_n: Option<Vec2>,
  last_tan: Vec2,
}

struct CubicCtx {
  q: QuadBez,
  utan0: Vec2,
  utan1: Vec2,
}

struct TwoPointSample<T> {
  a_n: T,
  b_n: T,
  c_n: T,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Diagonal2 preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Diagonal2 with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Diagonal2 coordinates and curve parameters as f64"
  )
)]
impl Diagonal2 {
  #[must_use]
  pub const fn new(xx: f64, yy: f64) -> Self {
    Self { xx, yy }
  }

  #[must_use]
  pub const fn inv(self) -> Self {
    Diagonal2::new(1.0 / self.xx, 1.0 / self.yy)
  }

  #[must_use]
  pub const fn abs(self) -> Self {
    Self::new(self.xx.abs(), self.yy.abs())
  }

  #[must_use]
  pub fn scale_normal(self, n: Vec2) -> Vec2 {
    let z = self * n;
    let z_hypot2 = z.hypot2();

    match crate::decision::Equality::from(matches!(
      f64::classify(z_hypot2),
      core::num::FpCategory::Zero
    )) {
      crate::decision::Equality::Equal => Vec2::ZERO,
      crate::decision::Equality::Unequal => {
        let inv_scale = 1.0 / z_hypot2.sqrt();
        self.abs() * z * inv_scale
      }
    }
  }
}

impl core::ops::Neg for Diagonal2 {
  type Output = Self;

  fn neg(self) -> Self {
    Diagonal2::new(-self.xx, -self.yy)
  }
}

impl core::ops::Mul<Vec2> for Diagonal2 {
  type Output = Vec2;

  fn mul(self, rhs: Vec2) -> Vec2 {
    Vec2::new(self.xx * rhs.x, self.yy * rhs.y)
  }
}

impl core::ops::Mul<Point> for Diagonal2 {
  type Output = Point;

  fn mul(self, rhs: Point) -> Point {
    Point::new(self.xx * rhs.x, self.yy * rhs.y)
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "expand_path preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call expand_path with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply expand_path coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn expand_path(
  path: impl Shape,
  mut expand: Diagonal2,
  join: Join,
  miter_limit: f64,
  tolerance: f64,
) -> BezPath {
  let Ok(closed) = close_subpaths(path.path_elements(tolerance));
  let Ok(area) = segments(closed).area();

  match area.partial_cmp(&0.0) {
    Some(Equal | Greater) => {
      expand = -expand;
    }
    Some(Less) | None => {}
  }

  expand_path_signed(path, expand, join, miter_limit, tolerance)
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "expand_path_signed preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call expand_path_signed with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply expand_path_signed coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn expand_path_signed(
  path: impl Shape,
  expand: Diagonal2,
  join: Join,
  miter_limit: f64,
  tolerance: f64,
) -> BezPath {
  let result = BezPath::new();
  let mut ctx = ExpandCtx {
    expand,
    join,
    miter_limit,
    tolerance,
    result,
    first_n: None,
    first_tan: Vec2::default(),
    last_pt: Point::default(),
    last_n: None,
    last_tan: Vec2::default(),
  };
  let mut first_pt = Point::default();

  for el in path.path_elements(tolerance) {
    let Ok(()) = ctx.apply(el, &mut first_pt);
  }

  let Ok(()) = ctx.do_close_path(first_pt);
  ctx.result
}

enum Incoming {
  Line,
  Curve,
}

use crate::decision::Location;
use console_core_never::Never;

impl ExpandCtx<f64> {
  fn apply(&mut self, el: PathEl, first: &mut Point) -> Result<(), Never> {
    match el {
      PathEl::MoveTo(point) => {
        let Ok(()) = self.do_close_path(*first);
        *first = point;
        self.last_pt = point;
        Ok(())
      }
      PathEl::LineTo(p) => self.do_line(p),
      PathEl::QuadTo(a, b) => self.do_quad(a, b),
      PathEl::CurveTo(a, b, c) => self.do_cubic(a, b, c),
      PathEl::ClosePath => self.do_close_path(*first),
    }
  }

  fn in_tolerance(&self, v: Vec2) -> Result<Location, Never> {
    Ok(Location::from(v.hypot2() < self.tolerance * self.tolerance))
  }

  fn do_line(&mut self, p1: Point) -> Result<(), console_core_never::Never> {
    match crate::decision::Equality::from(p1 == self.last_pt) {
      crate::decision::Equality::Equal => {
        return Ok(());
      }
      crate::decision::Equality::Unequal => {}
    }

    let tan = p1 - self.last_pt;
    let n = self.expand.scale_normal(tan.turn_90());
    let Ok(()) = self.do_join(n, tan, Incoming::Line);
    let out_p1 = p1 + n;
    self.result.line_to(out_p1);
    self.last_n = Some(n);
    self.last_tan = tan;
    self.last_pt = p1;
    Ok(())
  }

  fn do_quad(&mut self, p1: Point, p2: Point) -> Result<(), console_core_never::Never> {
    let q0 = p1 - self.last_pt;
    let q1 = p2 - p1;

    let Ok(incoming) = self.in_tolerance(q0);
    let Ok(outgoing) = self.in_tolerance(q1);

    match (incoming, outgoing) {
      (Location::Inside, _) | (_, Location::Inside) => return self.do_line(p2),
      (Location::Outside, Location::Outside) => {}
    }

    let einv = self.expand.inv();
    let utan0 = (einv * q0).normalize();
    let utan1 = (einv * q1).normalize();
    let det = utan1.cross(utan0);

    match (det.abs()).partial_cmp(&(1e-10)) {
      Some(Less) => {
        let Ok(()) = self.do_line(p2);
        return Ok(());
      }
      Some(Equal | Greater) | None => {}
    }

    let utanm = (einv * (p2 - self.last_pt)).normalize();
    let n0 = self.expand.abs() * utan0.turn_90();
    let n1 = self.expand.abs() * utan1.turn_90();
    let mid_chord = self.last_pt.midpoint(p2);
    let m = mid_chord.midpoint(p1) + self.expand.abs() * utanm.turn_90();
    let out_p0 = self.last_pt + n0;
    let out_p3 = p2 + n1;
    let rhs = einv * (m - out_p0.midpoint(out_p3));
    let idet = (8. / 3.) / det;
    let a = (utan1.cross(rhs) * idet).max(0.0);
    let b = (utan0.cross(rhs) * idet).max(0.0);
    let Ok(()) = self.do_join(n0, q0, Incoming::Curve);
    let out_p1 = out_p0 + self.expand * (a * utan0);
    let out_p2 = out_p3 - self.expand * (b * utan1);
    self.result.curve_to(out_p1, out_p2, out_p3);
    self.last_n = Some(n1);
    self.last_tan = q1;
    self.last_pt = p2;
    Ok(())
  }

  fn do_cubic(
    &mut self,
    p1: Point,
    p2: Point,
    p3: Point,
  ) -> Result<(), console_core_never::Never> {
    let einv = self.expand.inv();
    let c = CubicBez::new(einv * self.last_pt, einv * p1, einv * p2, einv * p3);
    let Ok((tan0, tan1)) = PathSeg::Cubic(c).tangents();
    let utan0 = tan0.normalize();
    let utan1 = tan1.normalize();
    let q = c.deriv();
    let cx = CubicCtx { q, utan0, utan1 };

    let Ok(soln) = cx.solve();

    match soln {
      Some((a, b)) => {
        let n0 = self.expand.abs() * utan0.turn_90();
        let n1 = self.expand.abs() * utan1.turn_90();
        let Ok(()) = self.do_join(n0, self.expand * utan0, Incoming::Curve);
        let out_p3 = p3 + n1;

        let out_p1 = p1 + n0 + self.expand.abs() * (a * utan0);
        let out_p2 = p2 + n1 + self.expand.abs() * (b * utan1);
        self.result.curve_to(out_p1, out_p2, out_p3);
        self.last_n = Some(n1);
        self.last_tan = self.expand * utan1;
        self.last_pt = p3;
      }
      None => {
        let Ok(()) = self.do_line(p3);
      }
    }

    Ok(())
  }

  fn do_join(&mut self, n: Vec2, tan: Vec2, incoming: Incoming) -> Result<(), Never> {
    let last = match self.last_n {
      Some(last) => last,
      None => {
        self.result.move_to(self.last_pt + n);
        self.first_n = Some(n);
        self.first_tan = tan;
        return Ok(());
      }
    };
    let Ok(location) = self.in_tolerance(n - last);

    match location {
      Location::Inside => Ok(()),
      Location::Outside => self.connect([last, n, tan], incoming),
    }
  }

  fn connect(&mut self, [last, n, tan]: [Vec2; 3], incoming: Incoming) -> Result<(), Never> {
    let turn = self.last_tan.cross(tan) * self.expand.xx;

    match (turn.partial_cmp(&0.0), self.join) {
      (Some(Less), Join::Round) => return self.round_corner(n, tan),
      (Some(Less), Join::Miter) => return self.miter([last, n, tan], incoming),
      (Some(Less), Join::Bevel) | (Some(Equal | Greater) | None, _) => {}
    }

    self.result.line_to(self.last_pt + n);
    Ok(())
  }

  fn miter(&mut self, [last, n, tan]: [Vec2; 3], incoming: Incoming) -> Result<(), Never> {
    let cross = self.last_tan.cross(tan);
    let dot = self.last_tan.dot(tan);
    let hypot = cross.hypot(dot);
    let limit = (hypot + dot) * self.miter_limit * self.miter_limit;

    match (2.0 * hypot).partial_cmp(&limit) {
      Some(Less) => {
        let h = (n - last).cross(tan) / cross;
        let corner = self.last_pt + last + h * self.last_tan;
        let Ok(()) = self.extend_corner(corner);

        match incoming {
          Incoming::Line => return Ok(()),
          Incoming::Curve => {}
        }
      }
      Some(Equal | Greater) | None => {}
    }

    self.result.line_to(self.last_pt + n);
    Ok(())
  }

  fn extend_corner(&mut self, corner: Point) -> Result<(), Never> {
    match self.result.elements_mut().last_mut() {
      Some(PathEl::LineTo(point)) => *point = corner,
      Some(PathEl::MoveTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) | PathEl::ClosePath)
      | None => self.result.line_to(corner),
    }

    Ok(())
  }

  fn round_corner(&mut self, n: Vec2, tan: Vec2) -> Result<(), Never> {
    let inverse = Diagonal2::new(self.expand.yy, self.expand.xx);
    let from = inverse * self.last_tan;
    let to = inverse * tan;
    let angle = from.cross(to).atan2(from.dot(to)).abs();
    let nt = self.expand * to.normalize();
    let transform = Affine::new([n.x, n.y, nt.x, nt.y, self.last_pt.x, self.last_pt.y]);
    let arc = Arc::new(Point::ORIGIN, (1.0, 1.0), -angle, angle, 0.0);
    let tolerance = self.tolerance / inverse.xx.abs().max(inverse.yy.abs());
    self
      .result
      .extend(arc.append_iter(tolerance).map(|el| transform * el));
    Ok(())
  }

  fn do_close_path(&mut self, first_pt: Point) -> Result<(), console_core_never::Never> {
    match self.first_n.take() {
      Some(first_n) => {
        match (first_pt.distance_squared(self.last_pt))
          .partial_cmp(&(self.tolerance * self.tolerance))
        {
          Some(Greater) => {
            let Ok(()) = self.do_line(first_pt);
          }
          Some(Less | Equal) | None => {}
        }

        let Ok(()) = self.do_join(first_n, self.first_tan, Incoming::Line);
        self.result.close_path();
      }
      None => {}
    }

    self.last_n = None;
    Ok(())
  }
}

impl CubicCtx {
  fn solve(&self) -> Result<Option<(f64, f64)>, Never> {
    let p = self.q.p1.to_vec2();
    let turn = p.cross(self.q.p0.to_vec2()) * self.q.p2.to_vec2().cross(p);

    match turn.partial_cmp(&0.0) {
      Some(Equal | Greater) => {
        let Ok(candidate) = try_one_point(self);

        match candidate {
          Some(solution) => return Ok(Some(solution)),
          None => {}
        }
      }
      Some(Less) | None => {}
    }

    two_point_linear(self)
  }
}

fn try_one_point(cx: &CubicCtx) -> Result<Option<(f64, f64)>, console_core_never::Never> {
  let tan = cx.q.eval(0.5).to_vec2();
  let tan_hypot2 = tan.hypot2();

  match (tan_hypot2).partial_cmp(&(1e-12)) {
    Some(Less) => {
      return Ok(None);
    }
    Some(Equal | Greater) | None => {}
  }

  let utan = tan / tan_hypot2.sqrt();
  let z = (utan - 0.5 * (cx.utan0 + cx.utan1)).turn_90();
  let cross = cx.utan0.cross(cx.utan1);

  match (cross.abs()).partial_cmp(&(1e-12)) {
    Some(Less) => {
      return Ok(None);
    }
    Some(Equal | Greater) | None => {}
  }

  let idet = (8. / 3.) / cross;
  let a = z.cross(cx.utan1) * idet;
  let b = cx.utan0.cross(z) * idet;

  Ok(Some((a, b)))
}

fn two_point_linear(cx: &CubicCtx) -> Result<Option<(f64, f64)>, console_core_never::Never> {
  const T0: f64 = 0.35;
  let [first, second] = [T0, 1.0 - T0].map(|t| {
    let utan = cx.q.eval(t).to_vec2().normalize();
    let n = utan.turn_90();
    let utan0_n = cx.utan0.dot(n);
    let utan1_n = cx.utan1.dot(n);
    let utan0xn = cx.utan0.dot(utan);
    let utan1xn = cx.utan1.dot(utan);
    let mt = 1.0 - t;
    let b0 = mt * mt * mt;
    let b1 = 3.0 * mt * t * mt;
    let b2 = 3.0 * mt * t * t;
    let b3 = t * t * t;
    let a_n = b1 * utan0_n;
    let b_n = b2 * utan1_n;
    let c_n = (b0 + b1) * utan0xn + (b2 + b3) * utan1xn - 1.0;
    TwoPointSample { a_n, b_n, c_n }
  });
  let det = first.a_n * second.b_n - second.a_n * first.b_n;

  match crate::decision::Equality::from(
    !(det.abs().partial_cmp(&1e-12) != Some(core::cmp::Ordering::Greater)),
  ) {
    crate::decision::Equality::Unequal => {
      return Ok(None);
    }
    crate::decision::Equality::Equal => {}
  }

  let idet = -1.0 / det;
  let a = idet * (first.c_n * second.b_n - second.c_n * first.b_n);
  let b = idet * (first.a_n * second.c_n - second.a_n * first.c_n);
  Ok(Some((a, b)))
}

#[cfg(test)]
mod tests {
  use core::f64::consts::PI;

  use crate::{
    Affine, BezPath, Circle, Diagonal2, Join, ParamCurveMoments, PathEl, Point, Rect, Shape,
    Size, Vec2, expand_path,
  };

  #[test]
  fn expand_circle_basic() {
    const CENTER: Point = Point::new(100., 100.);
    const RADIUS: f64 = 10.0;
    let circle = Circle::new(CENTER, RADIUS);
    let expected_area = PI * RADIUS.powi(2);
    let expected_perimeter = 2.0 * PI * RADIUS;
    assert!((circle.area() - expected_area).abs() < 1e-9);
    assert!((circle.perimeter(1e-12) - expected_perimeter).abs() < 1e-9);
    const R_DELTA: f64 = 2.0;
    const EXPAND: Diagonal2 = Diagonal2::new(R_DELTA, R_DELTA);
    let expanded = expand_path(circle, EXPAND, Join::Bevel, 4.0, 1e-3);
    let expected_area_expanded = PI * (RADIUS + R_DELTA).powi(2);
    let expected_perimeter_expanded = 2.0 * PI * (RADIUS + R_DELTA);
    assert!((expanded.area() - expected_area_expanded).abs() < 4e-2);
    assert!((expanded.perimeter(1e-12) - expected_perimeter_expanded).abs() < 3e-3);

    let mirror = Affine::reflect(CENTER, Vec2::new(0.0, 1.0));

    let circle_mirror = mirror * circle.to_path(1e-3);
    let expanded_mirror = expand_path(circle_mirror, EXPAND, Join::Bevel, 4.0, 1e-3);
    assert!((-expanded_mirror.area() - expected_area_expanded).abs() < 4e-2);
    assert!((expanded_mirror.perimeter(1e-12) - expected_perimeter_expanded).abs() < 3e-3);
  }

  #[test]
  fn expand_ellipse_anisotropic() {
    const CENTER: Point = Point::new(100., 100.);
    const RADIUS: f64 = 10.0;
    let circle = Circle::new(CENTER, RADIUS);
    const STRETCH: f64 = 2.717;
    let ellipse = Affine::scale_non_uniform(STRETCH, 1.0) * circle;
    let expected_area = PI * RADIUS.powi(2) * STRETCH;
    assert!((ellipse.area() - expected_area).abs() < 1e-9);
    const R_DELTA: f64 = 2.0;
    const EXPAND: Diagonal2 = Diagonal2::new(R_DELTA * STRETCH, R_DELTA);
    let expanded = expand_path(ellipse, EXPAND, Join::Bevel, 4.0, 1e-3);
    let expected_area_expanded = PI * (RADIUS + R_DELTA).powi(2) * STRETCH;
    assert!((expanded.area() - expected_area_expanded).abs() < 4e-2);
  }

  #[test]
  fn expand_rect() {
    const CENTER: Point = Point::new(100., 100.);
    const SIZE: Size = Size::new(30., 20.);
    let rect = Rect::from_center_size(CENTER, SIZE);
    assert!((rect.area() - SIZE.area()).abs() < 1e-9);
    const EXPAND: Diagonal2 = Diagonal2::new(10.0, 10.0);
    let mitered = expand_path(rect, EXPAND, Join::Miter, 4.0, 1e-3);
    let expected_area_mitered = (SIZE.width + 2.0 * EXPAND.xx) * (SIZE.height + 2.0 * EXPAND.yy);
    assert!((mitered.area() - expected_area_mitered).abs() < 1e-9);

    let beveled = expand_path(rect, EXPAND, Join::Bevel, 4.0, 1e-3);
    let expected_area_beveled = expected_area_mitered - 2.0 * EXPAND.xx * EXPAND.yy;
    assert!((beveled.area() - expected_area_beveled).abs() < 1e-9);

    let rounded = expand_path(rect, EXPAND, Join::Round, 4.0, 0.1);
    let expected_area_rounded = expected_area_mitered - (4.0 - PI) * EXPAND.xx * EXPAND.yy;
    assert!((rounded.area() - expected_area_rounded).abs() < 1e-1);
  }

  #[test]
  fn expand_rounding_tolerance() {
    const CENTER: Point = Point::new(100., 100.);
    const SIZE: Size = Size::new(30., 20.);
    let rect = Rect::from_center_size(CENTER, SIZE);
    const EXPAND: Diagonal2 = Diagonal2::new(10.0, 10.0);
    let expected_area_mitered = (SIZE.width + 2.0 * EXPAND.xx) * (SIZE.height + 2.0 * EXPAND.yy);
    let expected_area_rounded = expected_area_mitered - (4.0 - PI) * EXPAND.xx * EXPAND.yy;
    let rounded = expand_path(rect, EXPAND, Join::Round, 4.0, 1e-3);
    assert!((rounded.area() - expected_area_rounded).abs() < 2e-3);

    let rounded_fine = expand_path(rect, EXPAND, Join::Round, 4.0, 1e-6);
    assert!((rounded_fine.area() - expected_area_rounded).abs() < 3e-5);
  }

  #[test]
  fn expand_glyph_shape() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg(
      "M10.359375,-0.359375 Q6.484375,-0.359375 4.0625,2.1875 Q1.640625,4.734375 1.640625,8.984375 \
             L1.640625,9.578125 Q1.640625,12.40625 2.71875,14.625 Q3.796875,16.859375 5.734375,18.109375 \
             Q7.6875,19.375 9.953125,19.375 Q13.65625,19.375 15.703125,16.921875 Q17.765625,14.484375 17.765625,9.9375 \
             L17.765625,8.578125 L4.890625,8.578125 Q4.953125,5.765625 6.53125,4.03125 Q8.109375,2.296875 10.53125,2.296875 \
             Q12.25,2.296875 13.4375,3 Q14.640625,3.703125 15.546875,4.875 L17.53125,3.328125 Q15.140625,-0.359375 10.359375,-0.359375 Z \
             M9.953125,16.703125 Q7.984375,16.703125 6.640625,15.265625 Q5.3125,13.828125 5,11.25 L14.515625,11.25 L14.515625,11.5 \
             Q14.375,13.96875 13.171875,15.328125 Q11.984375,16.703125 9.953125,16.703125 Z",
    )?;
    const EXPAND: Diagonal2 = Diagonal2::new(1.5, 1.0);
    let expanded = expand_path(&path, EXPAND, Join::Round, 4.0, 0.1);

    const EXPECTED_AREA: f64 = -291.3217958410297;
    const EXPECTED_PERIMETER: f64 = 120.89147879578239;
    const EXPECTED_MOMENT_X: f64 = -2788.568539588466;
    const EXPECTED_MOMENT_Y: f64 = -2801.3818805722685;
    const EXPECTED_MOMENT_XX: f64 = -34280.940819978576;
    const EXPECTED_MOMENT_XY: f64 = -26971.281063345254;
    const EXPECTED_MOMENT_YY: f64 = -36722.298990246876;
    assert!((expanded.area() - EXPECTED_AREA).abs() < 1e-3);
    assert!((expanded.perimeter(1e-9) - EXPECTED_PERIMETER).abs() < 1e-3);
    let moments = expanded.moments();
    assert!((moments.moment_x - EXPECTED_MOMENT_X).abs() < 1e-3);
    assert!((moments.moment_y - EXPECTED_MOMENT_Y).abs() < 1e-3);
    assert!((moments.moment_xx - EXPECTED_MOMENT_XX).abs() < 1e-3);
    assert!((moments.moment_xy - EXPECTED_MOMENT_XY).abs() < 1e-3);
    assert!((moments.moment_yy - EXPECTED_MOMENT_YY).abs() < 1e-3);
    Ok(())
  }

  #[test]
  fn assert_expand_subpath_closed() {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((100.0, 0.0));
    path.line_to((100.0, 100.0));
    path.line_to((0.0, 100.0));

    let expanded = expand_path(path, Diagonal2::new(10.0, 10.0), Join::Miter, 4.0, 1e-3);
    assert_eq!(expanded.elements().last(), Some(&PathEl::ClosePath));
  }

  #[test]
  fn expand_degenerate_input() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M0,0 C0,0 0,0 0,0 Z")?;
    let expanded = expand_path(path, Diagonal2::new(10.0, 10.0), Join::Miter, 4.0, 1e-3);
    assert!(expanded.is_empty());
    Ok(())
  }

  #[test]
  fn expand_degenerate_ghost() {
    let mut path = BezPath::new();
    path.extend(Rect::new(0.0, 0.0, 10.0, 10.0).path_elements(1e-3));
    let expected = expand_path(&path, Diagonal2::new(1.0, 1.0), Join::Miter, 4.0, 1e-3);

    path.move_to((20.0, 20.0));
    path.close_path();
    let actual = expand_path(&path, Diagonal2::new(1.0, 1.0), Join::Miter, 4.0, 1e-3);

    assert_eq!(actual, expected);
  }

  #[test]
  fn expand_open_subpath_uses_implicit_close_for_area_sign() {
    let mut open = BezPath::new();
    open.move_to((100.0, 100.0));
    open.line_to((110.0, 100.0));
    open.line_to((100.0, 110.0));

    let mut closed = open.clone();
    closed.close_path();

    let expand = Diagonal2::new(1.0, 1.0);
    let open_expanded = expand_path(open, expand, Join::Miter, 4.0, 1e-3);
    let closed_expanded = expand_path(closed, expand, Join::Miter, 4.0, 1e-3);

    assert_eq!(open_expanded, closed_expanded);
  }
}
