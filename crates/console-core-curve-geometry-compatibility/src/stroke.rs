//! Copyright 2023 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::cmp::Ordering::{Equal, Greater, Less};
use core::{borrow::Borrow, f64::consts::PI};

use alloc::vec::Vec;

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

use crate::{
  Affine, Arc, BezPath, CubicBez, ParamCurve, ParamCurveArclen, PathEl, PathSeg, Point, QuadBez,
  Vec2, common::solve_quadratic,
};

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Join {
  Bevel,
  Miter,
  Round,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Cap {
  Butt,
  Square,
  Round,
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Stroke coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stroke {
  pub width: f64,
  pub join: Join,
  pub miter_limit: f64,
  pub start_cap: Cap,
  pub end_cap: Cap,
  pub dash_pattern: Dashes,
  pub dash_offset: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeOpts {
  opt_level: StrokeOptLevel,
  stable_dash_order: Order,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StrokeOptLevel {
  Subdivide,
  Optimized,
}

impl Default for StrokeOpts {
  fn default() -> Self {
    let opt_level = StrokeOptLevel::Subdivide;
    StrokeOpts {
      opt_level,
      stable_dash_order: Order::JoinEnds,
    }
  }
}

impl Default for Stroke {
  fn default() -> Self {
    Self::new(1.0)
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Stroke preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Stroke preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Stroke coordinates and curve parameters as f64"
  )
)]
impl Stroke {
  #[must_use]
  pub const fn new(width: f64) -> Self {
    Self {
      width,
      join: Join::Round,
      miter_limit: 4.0,
      start_cap: Cap::Round,
      end_cap: Cap::Round,
      dash_pattern: Dashes::new(),
      dash_offset: 0.0,
    }
  }

  #[must_use]
  pub const fn with_join(mut self, join: Join) -> Self {
    self.join = join;
    self
  }

  #[must_use]
  pub const fn with_miter_limit(mut self, limit: f64) -> Self {
    self.miter_limit = limit;
    self
  }

  #[must_use]
  pub const fn with_start_cap(mut self, cap: Cap) -> Self {
    self.start_cap = cap;
    self
  }

  #[must_use]
  pub const fn with_end_cap(mut self, cap: Cap) -> Self {
    self.end_cap = cap;
    self
  }

  #[must_use]
  pub const fn with_caps(mut self, cap: Cap) -> Self {
    self.start_cap = cap;
    self.end_cap = cap;
    self
  }

  #[must_use]
  pub fn with_dashes<P>(mut self, offset: f64, pattern: P) -> Self
  where
    P: IntoIterator,
    P::Item: Borrow<f64>,
  {
    self.dash_offset = offset;
    self.dash_pattern.clear();
    self
      .dash_pattern
      .extend(pattern.into_iter().map(|dash| *dash.borrow()));
    self
  }

  #[must_use]
  pub fn is_finite(&self) -> bool {
    match crate::decision::Precision::from(matches!(
      (
        self.width.is_finite(),
        self.miter_limit.is_finite(),
        self.dash_offset.is_finite()
      ),
      (true, true, true)
    )) {
      crate::decision::Precision::Finite => self.dash_pattern.iter().all(|dash| dash.is_finite()),
      crate::decision::Precision::NonFinite => false,
    }
  }

  #[must_use]
  pub fn is_nan(&self) -> bool {
    match crate::decision::Precision::from(
      !(!matches!(
        (
          self.width.is_nan(),
          self.miter_limit.is_nan(),
          self.dash_offset.is_nan()
        ),
        (false, false, false)
      )),
    ) {
      crate::decision::Precision::NonFinite => true,
      crate::decision::Precision::Finite => self.dash_pattern.iter().any(|dash| dash.is_nan()),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "StrokeOpts preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit008_no_bool_param",
  allow(
    explicit008_no_bool_param,
    reason = "StrokeOpts preserves its signature because the upstream entry point accepts a boolean from existing callers"
  )
)]
impl StrokeOpts {
  #[must_use]
  pub fn opt_level(mut self, opt_level: StrokeOptLevel) -> Self {
    self.opt_level = opt_level;
    self
  }

  #[must_use]
  pub fn stable_dash_order(mut self, stable: bool) -> Self {
    self.stable_dash_order = Order::from(stable);
    self
  }
}

pub type Dashes = Vec<f64>;

#[derive(Default, Debug)]
struct JoinThreshold<T>(T);

#[derive(Default, Debug)]
pub struct StrokeCtx {
  output: BezPath,
  forward_path: BezPath,
  backward_path: BezPath,
  result_path: BezPath,
  start_pt: Point,
  start_norm: Vec2,
  start_tan: Vec2,
  last_pt: Point,
  last_tan: Vec2,

  join_thresh: JoinThreshold<f64>,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "StrokeCtx preserves its signature because Kurbo clients use its return values directly"
  )
)]
impl StrokeCtx {
  #[must_use]
  pub fn output(&self) -> &BezPath {
    &self.output
  }
}

impl StrokeCtx {
  fn reset(&mut self) -> Result<(), console_core_never::Never> {
    self.output.truncate(0);
    self.forward_path.truncate(0);
    self.backward_path.truncate(0);
    self.start_pt = Point::default();
    self.start_norm = Vec2::default();
    self.start_tan = Vec2::default();
    self.last_pt = Point::default();
    self.last_tan = Vec2::default();
    self.join_thresh = JoinThreshold(0.0);
    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "stroke preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply stroke coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn stroke(
  path: impl IntoIterator<Item = PathEl>,
  style: &Stroke,
  opts: &StrokeOpts,
  tolerance: f64,
) -> BezPath {
  let mut ctx = StrokeCtx::default();
  stroke_with(path, style, opts, tolerance, &mut ctx);

  ctx.output
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "stroke_with preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply stroke_with coordinates and curve parameters as f64"
  )
)]
pub fn stroke_with(
  path: impl IntoIterator<Item = PathEl>,
  style: &Stroke,
  opts: &StrokeOpts,
  tolerance: f64,
  ctx: &mut StrokeCtx,
) {
  let Ok(dashed) = dash_iter(
    path.into_iter(),
    Length(style.dash_offset),
    &style.dash_pattern,
    opts.stable_dash_order,
  );
  let Ok(()) = stroke_undashed(dashed, style, Accuracy(tolerance), ctx);
}

fn stroke_undashed(
  path: impl IntoIterator<Item = PathEl>,
  style: &Stroke,
  tolerance: Accuracy<f64>,
  ctx: &mut StrokeCtx,
) -> Result<(), Never> {
  let Ok(()) = ctx.reset();
  ctx.join_thresh = JoinThreshold(2.0 * tolerance.0 / style.width);

  for element in path {
    let Ok(()) = ctx.apply(element, style, tolerance);
  }

  ctx.finish(style)
}

use console_core_never::Never;

impl StrokeCtx {
  fn apply(
    &mut self,
    element: PathEl,
    style: &Stroke,
    tolerance: Accuracy<f64>,
  ) -> Result<(), Never> {
    let start = self.last_pt;

    match element {
      PathEl::MoveTo(point) => {
        let Ok(()) = self.finish(style);
        self.start_pt = point;
        self.last_pt = point;
        Ok(())
      }
      PathEl::LineTo(end) => self.line_to(end, style),
      PathEl::QuadTo(a, end) => {
        self.curve_to(PathSeg::Quad(QuadBez::new(start, a, end)), style, tolerance)
      }
      PathEl::CurveTo(a, b, end) => self.curve_to(
        PathSeg::Cubic(CubicBez::new(start, a, b, end)),
        style,
        tolerance,
      ),
      PathEl::ClosePath => {
        let Ok(()) = self.line_to(self.start_pt, style);
        self.finish_closed(style)
      }
    }
  }

  fn line_to(&mut self, end: Point, style: &Stroke) -> Result<(), Never> {
    match crate::decision::Equality::from(end == self.last_pt) {
      crate::decision::Equality::Equal => Ok(()),
      crate::decision::Equality::Unequal => {
        let tangent = end - self.last_pt;
        let Ok(()) = self.do_join(style, tangent);
        self.last_tan = tangent;
        self.do_line(style, tangent, end)
      }
    }
  }

  fn curve_to(
    &mut self,
    segment: PathSeg,
    style: &Stroke,
    tolerance: Accuracy<f64>,
  ) -> Result<(), Never> {
    let curve = match segment {
      PathSeg::Line(line) => return self.line_to(line.p1, style),
      PathSeg::Quad(q) => q.raise(),
      PathSeg::Cubic(c) => c,
    };

    match (
      curve.p1 == curve.p0,
      curve.p2 == curve.p0,
      curve.p3 == curve.p0,
    ) {
      (true, true, true) => return Ok(()),
      _ => {}
    }

    let Ok((first, last)) = segment.tangents();
    let Ok(()) = self.do_join(style, first);
    let Ok(()) = self.do_cubic(style, curve, tolerance);
    self.last_tan = last;
    Ok(())
  }
}

use console_core_curve_geometry::integration::Accuracy;

struct Radians<T>(T);

enum CapEnd {
  Open,
  Close,
}

fn draw_cap(
  out: &mut BezPath,
  cap: Cap,
  center: Point,
  norm: Vec2,
  target: Option<Point>,
) -> Result<(), Never> {
  match (cap, target) {
    (Cap::Butt, Some(point)) => out.line_to(point),
    (Cap::Butt, None) => out.close_path(),
    (Cap::Round, _) => return round_cap(out, Accuracy(1e-3), center, norm),
    (Cap::Square, Some(_)) => return square_cap(out, CapEnd::Open, center, norm),
    (Cap::Square, None) => return square_cap(out, CapEnd::Close, center, norm),
  }

  Ok(())
}

fn round_cap(
  out: &mut BezPath,
  Accuracy(tolerance): Accuracy<f64>,
  center: Point,
  norm: Vec2,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = round_join(out, Accuracy(tolerance), center, norm, Radians(PI));
  Ok(())
}

fn round_join(
  out: &mut BezPath,
  Accuracy(tolerance): Accuracy<f64>,
  center: Point,
  norm: Vec2,
  Radians(angle): Radians<f64>,
) -> Result<(), console_core_never::Never> {
  let a = Affine::new([norm.x, norm.y, -norm.y, norm.x, center.x, center.y]);
  let arc = Arc::new(Point::ORIGIN, (1.0, 1.0), PI - angle, angle, 0.0);
  out.extend(arc.append_iter(tolerance).map(|el| a * el));
  Ok(())
}

fn round_join_rev(
  out: &mut BezPath,
  Accuracy(tolerance): Accuracy<f64>,
  center: Point,
  norm: Vec2,
  Radians(angle): Radians<f64>,
) -> Result<(), console_core_never::Never> {
  let a = Affine::new([norm.x, norm.y, norm.y, -norm.x, center.x, center.y]);
  let arc = Arc::new(Point::ORIGIN, (1.0, 1.0), PI - angle, angle, 0.0);
  out.extend(arc.append_iter(tolerance).map(|el| a * el));
  Ok(())
}

fn square_cap(
  out: &mut BezPath,
  end: CapEnd,
  center: Point,
  norm: Vec2,
) -> Result<(), console_core_never::Never> {
  let a = Affine::new([norm.x, norm.y, -norm.y, norm.x, center.x, center.y]);
  out.line_to(a * Point::new(1.0, 1.0));
  out.line_to(a * Point::new(-1.0, 1.0));

  match end {
    CapEnd::Close => {
      out.close_path();
    }
    CapEnd::Open => {
      out.line_to(a * Point::new(-1.0, 0.0));
    }
  }

  Ok(())
}

fn extend_reversed(
  out: &mut BezPath,
  elements: &[PathEl],
) -> Result<(), console_core_never::Never> {
  match elements.split_first() {
    Some((PathEl::MoveTo(start), edges)) => crate::bezpath::append_reversed(*start, edges, out),
    Some((
      PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) | PathEl::ClosePath,
      _,
    ))
    | None => Ok(()),
  }
}

impl StrokeCtx {
  fn finish(&mut self, style: &Stroke) -> Result<(), console_core_never::Never> {
    match crate::decision::Occupancy::from(self.forward_path.is_empty()) {
      crate::decision::Occupancy::Empty => {
        return Ok(());
      }
      crate::decision::Occupancy::Occupied => {}
    }

    self.output.extend(&self.forward_path);
    let back_els = self.backward_path.elements();
    let return_p = match back_els.last().and_then(PathEl::end_point) {
      Some(point) => point,
      None => return Ok(()),
    };
    let Ok(()) = draw_cap(
      &mut self.output,
      style.end_cap,
      self.last_pt,
      self.last_pt - return_p,
      Some(return_p),
    );
    let Ok(()) = extend_reversed(&mut self.output, back_els);
    let Ok(()) = draw_cap(
      &mut self.output,
      style.start_cap,
      self.start_pt,
      self.start_norm,
      None,
    );

    self.forward_path.truncate(0);
    self.backward_path.truncate(0);
    Ok(())
  }

  fn finish_closed(&mut self, style: &Stroke) -> Result<(), console_core_never::Never> {
    match crate::decision::Occupancy::from(self.forward_path.is_empty()) {
      crate::decision::Occupancy::Empty => {
        return Ok(());
      }
      crate::decision::Occupancy::Occupied => {}
    }

    let Ok(()) = self.do_join(style, self.start_tan);
    self.output.extend(&self.forward_path);
    self.output.close_path();
    let back_els = self.backward_path.elements();
    let last_pt = match back_els.last().and_then(PathEl::end_point) {
      Some(point) => point,
      None => return Ok(()),
    };
    self.output.move_to(last_pt);
    let Ok(()) = extend_reversed(&mut self.output, back_els);
    self.output.close_path();
    self.forward_path.truncate(0);
    self.backward_path.truncate(0);
    Ok(())
  }

  fn do_join(&mut self, style: &Stroke, tan0: Vec2) -> Result<(), console_core_never::Never> {
    let scale = 0.5 * style.width / tan0.hypot();
    let norm = scale * Vec2::new(-tan0.y, tan0.x);
    let p0 = self.last_pt;

    match self.forward_path.elements() {
      [] => {
        self.forward_path.move_to(p0 - norm);
        self.backward_path.move_to(p0 + norm);
        self.start_tan = tan0;
        self.start_norm = norm;
        Ok(())
      }
      [_, ..] => self.connect(style, tan0, norm),
    }
  }

  fn connect(&mut self, style: &Stroke, tangent: Vec2, norm: Vec2) -> Result<(), Never> {
    let cross = self.last_tan.cross(tangent);
    let dot = self.last_tan.dot(tangent);
    let hypot = cross.hypot(dot);

    match (dot <= 0.0, cross.abs() >= hypot * self.join_thresh.0) {
      (false, false) => return Ok(()),
      _ => {}
    }

    match style.join {
      Join::Bevel => {}
      Join::Miter => {
        let Ok(()) = self.miter(style, tangent, norm, [cross, dot, hypot]);
      }
      Join::Round => return self.round(norm, Radians(cross.atan2(dot))),
    }

    self.forward_path.line_to(self.last_pt - norm);
    self.backward_path.line_to(self.last_pt + norm);
    Ok(())
  }

  fn miter(
    &mut self,
    style: &Stroke,
    tangent: Vec2,
    norm: Vec2,
    [cross, dot, hypot]: [f64; 3],
  ) -> Result<(), Never> {
    match (2.0 * hypot).partial_cmp(&((hypot + dot) * style.miter_limit.powi(2))) {
      Some(Less) => {}
      Some(Equal | Greater) | None => return Ok(()),
    }

    let ab = self.last_tan;
    let last_normal = (0.5 * style.width / ab.hypot()) * Vec2::new(-ab.y, ab.x);
    let (outer, inner, sign) = match cross.partial_cmp(&0.0) {
      Some(Greater) => (&mut self.forward_path, &mut self.backward_path, -1.0),
      Some(Less) => (&mut self.backward_path, &mut self.forward_path, 1.0),
      Some(Equal) | None => return Ok(()),
    };
    let from = self.last_pt + last_normal * sign;
    let to = self.last_pt + norm * sign;
    let h = ab.cross(to - from) / cross;
    outer.line_to(to - tangent * h);
    inner.line_to(self.last_pt);
    Ok(())
  }

  fn round(&mut self, norm: Vec2, Radians(angle): Radians<f64>) -> Result<(), Never> {
    match angle.partial_cmp(&0.0) {
      Some(Greater) => {
        self.backward_path.line_to(self.last_pt + norm);
        round_join(
          &mut self.forward_path,
          Accuracy(1e-3),
          self.last_pt,
          norm,
          Radians(angle),
        )
      }
      Some(Less | Equal) | None => {
        self.forward_path.line_to(self.last_pt - norm);
        round_join_rev(
          &mut self.backward_path,
          Accuracy(1e-3),
          self.last_pt,
          -norm,
          Radians(-angle),
        )
      }
    }
  }

  fn do_line(
    &mut self,
    style: &Stroke,
    tangent: Vec2,
    p1: Point,
  ) -> Result<(), console_core_never::Never> {
    let scale = 0.5 * style.width / tangent.hypot();
    let norm = scale * Vec2::new(-tangent.y, tangent.x);
    self.forward_path.line_to(p1 - norm);
    self.backward_path.line_to(p1 + norm);
    self.last_pt = p1;
    Ok(())
  }

  fn do_cubic(
    &mut self,
    style: &Stroke,
    c: CubicBez,
    Accuracy(tolerance): Accuracy<f64>,
  ) -> Result<(), console_core_never::Never> {
    let Ok(projection) = Projection::for_cubic(c, Accuracy(tolerance));

    match projection {
      Some(line) => return self.do_linear(style, c, line),
      None => {}
    }

    crate::offset::offset_cubic(c, -0.5 * style.width, tolerance, &mut self.result_path);
    self.forward_path.extend(self.result_path.iter().skip(1));
    crate::offset::offset_cubic(c, 0.5 * style.width, tolerance, &mut self.result_path);
    self.backward_path.extend(self.result_path.iter().skip(1));
    self.last_pt = c.p3;
    Ok(())
  }

  fn do_linear(
    &mut self,
    style: &Stroke,
    c: CubicBez,
    Projection {
      coordinates: p,
      origin: ref_pt,
      axis: ref_vec,
    }: Projection<f64>,
  ) -> Result<(), console_core_never::Never> {
    let style_2 = Stroke::new(style.width).with_join(Join::Round);

    let Ok((tan0, tan1)) = PathSeg::Cubic(c).tangents();
    self.last_tan = tan0;

    let [start, first, second, end] = p;
    let c0 = first - start;
    let c1 = 2.0 * second - 4.0 * first + 2.0 * start;
    let c2 = end - 3.0 * second + 3.0 * first - start;
    let roots = solve_quadratic(c0, c1, c2);

    const EPSILON: f64 = 1e-6;

    for t in roots {
      match crate::decision::CriterionMet::from(match t.partial_cmp(&EPSILON) {
        Some(Greater) => t < 1.0 - EPSILON,
        Some(Less | Equal) | None => false,
      }) {
        crate::decision::CriterionMet::Satisfied => {
          let mt = 1.0 - t;
          let z = mt * (mt * mt * start + 3.0 * t * (mt * first + t * second)) + t * t * t * end;
          let p_2 = ref_pt + z * ref_vec;
          let tan = p_2 - self.last_pt;
          let Ok(()) = self.do_join(&style_2, tan);
          let Ok(()) = self.do_line(&style_2, tan, p_2);
          self.last_tan = tan;
        }
        crate::decision::CriterionMet::Unsatisfied => {}
      }
    }

    let tan = c.p3 - self.last_pt;
    let Ok(()) = self.do_join(&style_2, tan);
    let Ok(()) = self.do_line(&style_2, tan, c.p3);
    self.last_tan = tan;
    let Ok(()) = self.do_join(&style_2, tan1);
    Ok(())
  }
}

struct Projection<T> {
  coordinates: [T; 4],
  origin: Point,
  axis: Vec2,
}

impl Projection<f64> {
  fn for_cubic(c: CubicBez, Accuracy(tolerance): Accuracy<f64>) -> Result<Option<Self>, Never> {
    let chord = c.p3 - c.p0;
    let first = c.p1 - c.p0;
    let last = c.p3 - c.p2;
    let mut axis = chord;

    for candidate in [first, last] {
      match candidate.hypot2().partial_cmp(&axis.hypot2()) {
        Some(Greater) => axis = candidate,
        Some(Less | Equal) | None => {}
      }
    }

    let coordinates = [c.p0, c.p1, c.p2, c.p3].map(|p| p.to_vec2().dot(axis));
    let Ok(test) = Self::classify(coordinates);
    let length2 = axis.hypot2();
    let threshold = tolerance.powi(2) * length2;
    let flat = [first, last, chord]
      .iter()
      .all(|edge| edge.cross(axis).powi(2) < threshold);

    match (test, flat) {
      (crate::decision::CriterionMet::Satisfied, true) => {
        let [start, _, _, end] = coordinates;
        let direction = axis / length2;
        let origin = c.p0.midpoint(c.p3) - 0.5 * (start + end) * direction;
        Ok(Some(Self {
          coordinates,
          origin,
          axis: direction,
        }))
      }
      _ => Ok(None),
    }
  }

  fn classify([start, a, b, end]: [f64; 4]) -> Result<crate::decision::CriterionMet, Never> {
    let margin = 0.01 * (end - start);
    Ok(crate::decision::CriterionMet::from(matches!(
      (end <= start, a > b, a < start + margin, b > end - margin),
      (true, _, _, _) | (_, true, _, _) | (_, _, true, _) | (_, _, _, true)
    )))
  }
}

mod dashes;
use dashes::{Length, Order, dash_iter};

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "dash preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply dash coordinates and curve parameters as f64"
  )
)]
#[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
pub fn dash<'a>(
  inner: impl Iterator<Item = PathEl> + 'a,
  dash_offset: f64,
  dashes: &'a [f64],
) -> impl Iterator<Item = PathEl> + 'a {
  let Ok(iter) = dash_iter(inner, Length(dash_offset), dashes, Order::JoinEnds);
  iter
}

#[cfg(test)]
mod tests {
  use super::{Length, Order, dash_iter};
  use crate::{
    BezPath, Cap::Butt, CubicBez, Join::Miter, Line, PathEl, PathSeg, Shape, Stroke, StrokeOpts,
    dash, segments, stroke,
  };
  use alloc::{vec, vec::Vec};

  #[test]
  fn pathological_stroke() {
    let curve = CubicBez::new(
      (602.469, 286.585),
      (641.975, 286.585),
      (562.963, 286.585),
      (562.963, 286.585),
    );
    let path = curve.into_path(0.1);
    let stroke_style = Stroke::new(1.);
    let stroked = stroke(path, &stroke_style, &StrokeOpts::default(), 0.001);
    assert!(stroked.is_finite());
  }

  #[test]
  fn dash_miter_join() {
    let path = BezPath::from_vec(vec![
      PathEl::MoveTo(crate::Point::from((70.0, 80.0))),
      PathEl::LineTo(crate::Point::from((0.0, 80.0))),
      PathEl::LineTo(crate::Point::from((0.0, 77.0))),
    ]);
    let expected_stroke = BezPath::from_vec(vec![
      PathEl::MoveTo(crate::Point::from((70.0, 90.0))),
      PathEl::LineTo(crate::Point::from((0.0, 90.0))),
      PathEl::LineTo(crate::Point::from((-10.0, 90.0))),
      PathEl::LineTo(crate::Point::from((-10.0, 80.0))),
      PathEl::LineTo(crate::Point::from((-10.0, 77.0))),
      PathEl::LineTo(crate::Point::from((10.0, 77.0))),
      PathEl::LineTo(crate::Point::from((10.0, 80.0))),
      PathEl::LineTo(crate::Point::from((0.0, 80.0))),
      PathEl::LineTo(crate::Point::from((0.0, 70.0))),
      PathEl::LineTo(crate::Point::from((70.0, 70.0))),
      PathEl::ClosePath,
    ]);
    let stroke_style = Stroke::new(20.0)
      .with_join(Miter)
      .with_caps(Butt)
      .with_dashes(0.0, [73.0, 12.0]);
    let stroke = stroke(path, &stroke_style, &StrokeOpts::default(), 0.25);
    assert_eq!(stroke, expected_stroke);
  }

  #[test]
  fn broken_strokes() {
    let broken_cubics = [
      [
        (465.24423, 107.11105),
        (475.50754, 107.11105),
        (475.50754, 107.11105),
        (475.50754, 107.11105),
      ],
      [(0., -0.01), (128., 128.001), (128., -0.01), (0., 128.001)],
      [(0., 0.), (0., -10.), (0., -10.), (0., 10.)],
      [(10., 0.), (0., 0.), (20., 0.), (10., 0.)],
      [(39., -39.), (40., -40.), (40., -40.), (0., 0.)],
      [(40., 40.), (0., 0.), (200., 200.), (0., 0.)],
      [(0., 0.), (1e-2, 0.), (-1e-2, 0.), (0., 0.)],
      [
        (400.75, 100.05),
        (400.75, 100.05),
        (100.05, 300.95),
        (100.05, 300.95),
      ],
      [(0.5, 0.), (0., 0.), (20., 0.), (10., 0.)],
      [(10., 0.), (0., 0.), (10., 0.), (10., 0.)],
    ];
    let stroke_style = Stroke::new(30.).with_caps(Butt).with_join(Miter);

    for cubic in &broken_cubics {
      let path = CubicBez::new(
        match cubic {
          &[_explicit_element, ..] => _explicit_element,
        },
        match cubic {
          &[_, _explicit_element, ..] => _explicit_element,
        },
        match cubic {
          &[_, _, _explicit_element, ..] => _explicit_element,
        },
        match cubic {
          &[_, _, _, _explicit_element, ..] => _explicit_element,
        },
      )
      .into_path(0.1);
      let stroked = stroke(path, &stroke_style, &StrokeOpts::default(), 0.001);
      assert!(stroked.is_finite());
    }
  }

  #[test]
  fn dash_sequence() {
    let shape = Line::new((0.0, 0.0), (21.0, 0.0));
    let dashes = [1., 5., 2., 5.];
    let expansion = [
      PathSeg::Line(Line::new((6., 0.), (8., 0.))),
      PathSeg::Line(Line::new((13., 0.), (14., 0.))),
      PathSeg::Line(Line::new((19., 0.), (21., 0.))),
      PathSeg::Line(Line::new((0., 0.), (1., 0.))),
    ];
    let iter = segments(dash(shape.path_elements(0.), 0., &dashes));
    assert_eq!(iter.collect::<Vec<PathSeg>>(), expansion);
  }

  #[test]
  fn dash_sequence_closed_path() {
    let shape = crate::Rect::from_points((0.0, 0.0), (4.0, 4.0));
    let dashes = [5., 1.];
    let expansion = [
      PathEl::MoveTo(crate::Point::from((4.0, 2.0))),
      PathEl::LineTo(crate::Point::from((4.0, 4.0))),
      PathEl::LineTo(crate::Point::from((1.0, 4.0))),
      PathEl::MoveTo(crate::Point::from((0.0, 4.0))),
      PathEl::LineTo(crate::Point::from((0.0, 0.0))),
      PathEl::LineTo(crate::Point::from((4.0, 0.0))),
      PathEl::LineTo(crate::Point::from((4.0, 1.0))),
    ];
    let iter = dash(shape.path_elements(0.), 0., &dashes);
    assert_eq!(iter.collect::<Vec<PathEl>>(), expansion);
  }

  #[test]
  fn dash_sequence_stable_order() {
    let shape = Line::new((0.0, 0.0), (21.0, 0.0));
    let dashes = [1., 5., 2., 5.];
    let expansion = [
      PathSeg::Line(Line::new((0., 0.), (1., 0.))),
      PathSeg::Line(Line::new((6., 0.), (8., 0.))),
      PathSeg::Line(Line::new((13., 0.), (14., 0.))),
      PathSeg::Line(Line::new((19., 0.), (21., 0.))),
    ];
    let Ok(stable) = dash_iter(shape.path_elements(0.), Length(0.), &dashes, Order::Stable);
    let iter = segments(stable);
    assert_eq!(iter.collect::<Vec<PathSeg>>(), expansion);
  }

  #[test]
  fn dash_sequence_closed_path_stable_order() {
    let shape = crate::Rect::from_points((0.0, 0.0), (4.0, 4.0));
    let dashes = [5., 1.];
    let expansion = [
      PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
      PathEl::LineTo(crate::Point::from((4.0, 0.0))),
      PathEl::LineTo(crate::Point::from((4.0, 1.0))),
      PathEl::MoveTo(crate::Point::from((4.0, 2.0))),
      PathEl::LineTo(crate::Point::from((4.0, 4.0))),
      PathEl::LineTo(crate::Point::from((1.0, 4.0))),
      PathEl::MoveTo(crate::Point::from((0.0, 4.0))),
      PathEl::LineTo(crate::Point::from((0.0, 0.0))),
    ];
    let Ok(iter) = dash_iter(shape.path_elements(0.), Length(0.), &dashes, Order::Stable);
    assert_eq!(iter.collect::<Vec<PathEl>>(), expansion);
  }

  #[test]
  fn dash_sequence_offset() {
    let shape = Line::new((0.0, 0.0), (21.0, 0.0));
    let dashes = [1., 5., 2., 5.];
    let expansion = [
      PathSeg::Line(Line::new((3., 0.), (5., 0.))),
      PathSeg::Line(Line::new((10., 0.), (11., 0.))),
      PathSeg::Line(Line::new((16., 0.), (18., 0.))),
    ];
    let iter = segments(dash(shape.path_elements(0.), 3., &dashes));
    assert_eq!(iter.collect::<Vec<PathSeg>>(), expansion);
  }

  #[test]
  fn dash_stable_order_multi_subpath() {
    let mut path = BezPath::new();
    path.move_to((0., 0.));
    path.line_to((2., 0.));
    path.line_to((2., 2.));
    path.line_to((0., 2.));
    path.close_path();
    path.move_to((10., 10.));
    path.line_to((15., 10.));
    path.line_to((15., 14.));
    path.line_to((10., 14.));
    path.close_path();
    let dashes = [3., 1.];
    let expansion = [
      PathEl::MoveTo(crate::Point::from((0., 0.))),
      PathEl::LineTo(crate::Point::from((2., 0.))),
      PathEl::LineTo(crate::Point::from((2., 1.))),
      PathEl::MoveTo(crate::Point::from((2., 2.))),
      PathEl::LineTo(crate::Point::from((0., 2.))),
      PathEl::LineTo(crate::Point::from((0., 1.))),
      PathEl::MoveTo(crate::Point::from((10., 10.))),
      PathEl::LineTo(crate::Point::from((13., 10.))),
      PathEl::MoveTo(crate::Point::from((14., 10.))),
      PathEl::LineTo(crate::Point::from((15., 10.))),
      PathEl::LineTo(crate::Point::from((15., 12.))),
      PathEl::MoveTo(crate::Point::from((15., 13.))),
      PathEl::LineTo(crate::Point::from((15., 14.))),
      PathEl::LineTo(crate::Point::from((13., 14.))),
      PathEl::MoveTo(crate::Point::from((12., 14.))),
      PathEl::LineTo(crate::Point::from((10., 14.))),
      PathEl::LineTo(crate::Point::from((10., 13.))),
      PathEl::MoveTo(crate::Point::from((10., 12.))),
      PathEl::LineTo(crate::Point::from((10., 10.))),
    ];
    let Ok(iter) = dash_iter(path.into_iter(), Length(0.), &dashes, Order::Stable);
    assert_eq!(iter.collect::<Vec<PathEl>>(), expansion);
  }

  #[test]
  fn dash_negative_offset() {
    let shape = Line::new((0.0, 0.0), (28.0, 0.0));
    let dashes = [4., 2.];
    let pos = segments(dash(shape.path_elements(0.), 60., &dashes)).collect::<Vec<PathSeg>>();
    let neg = segments(dash(shape.path_elements(0.), -60., &dashes)).collect::<Vec<PathSeg>>();
    assert_eq!(neg, pos);
  }

  #[test]
  fn dash_odd_length_matches_doubled() {
    let shape = Line::new((0.0, 0.0), (50.0, 0.0));
    let odd = [10.];
    let doubled = [10., 10.];

    for offset in [0., 5., 9., 10., 11., 15., 20., 25., 100., -7.] {
      let from_odd =
        segments(dash(shape.path_elements(0.), offset, &odd)).collect::<Vec<PathSeg>>();
      let from_doubled =
        segments(dash(shape.path_elements(0.), offset, &doubled)).collect::<Vec<PathSeg>>();
      assert_eq!(from_odd, from_doubled, "mismatch at offset {offset}");
    }
  }

  #[test]
  fn dash_three_element_matches_doubled() {
    let shape = Line::new((0.0, 0.0), (200.0, 0.0));
    let three = [20., 10., 3.];
    let doubled = [20., 10., 3., 20., 10., 3.];

    for offset in [0., 15., 32., 33., 34., 50., 66., 99.] {
      let from_three =
        segments(dash(shape.path_elements(0.), offset, &three)).collect::<Vec<PathSeg>>();
      let from_doubled =
        segments(dash(shape.path_elements(0.), offset, &doubled)).collect::<Vec<PathSeg>>();
      assert_eq!(from_three, from_doubled, "mismatch at offset {offset}");
    }
  }

  #[test]
  fn stroke_is_finite_fields() {
    let finite = Stroke::new(2.0)
      .with_miter_limit(4.0)
      .with_dashes(0.0, [1.0, 2.0]);
    assert!(finite.is_finite());

    let non_finite_width = Stroke::new(f64::INFINITY);
    assert!(!non_finite_width.is_finite());

    let non_finite_miter = Stroke::new(2.0).with_miter_limit(f64::NAN);
    assert!(!non_finite_miter.is_finite());

    let non_finite_dash_offset = Stroke::new(2.0).with_dashes(f64::NEG_INFINITY, [1.0, 2.0]);
    assert!(!non_finite_dash_offset.is_finite());

    let non_finite_dash_pattern = Stroke::new(2.0).with_dashes(0.0, [1.0, f64::NAN]);
    assert!(!non_finite_dash_pattern.is_finite());
  }

  #[test]
  fn stroke_is_nan_fields() {
    let finite = Stroke::new(2.0)
      .with_miter_limit(4.0)
      .with_dashes(0.0, [1.0, 2.0]);
    assert!(!finite.is_nan());

    let nan_width = Stroke::new(f64::NAN);
    assert!(nan_width.is_nan());

    let nan_miter = Stroke::new(2.0).with_miter_limit(f64::NAN);
    assert!(nan_miter.is_nan());

    let nan_dash_offset = Stroke::new(2.0).with_dashes(f64::NAN, [1.0, 2.0]);
    assert!(nan_dash_offset.is_nan());

    let nan_dash_pattern = Stroke::new(2.0).with_dashes(0.0, [1.0, f64::NAN]);
    assert!(nan_dash_pattern.is_nan());

    let infinite_width = Stroke::new(f64::INFINITY);
    assert!(!infinite_width.is_nan());
  }
}
