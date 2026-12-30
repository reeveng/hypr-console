//! Bézier paths (up to cubic).
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::cmp::Ordering::{Equal, Greater, Less};
use core::iter::{Extend, FromIterator};
pub(crate) mod traversal;
use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_state_machine::{Never, SingleEffectMachine};
use core::ops::{Mul, Range};
use traversal::Cursor;

use alloc::vec::Vec;

use console_core_fixed_capacity_vectors::FixedVec;

use crate::MAX_EXTREMA;
use crate::common::{solve_cubic, solve_quadratic};
use crate::{
  Affine, CubicBez, Line, Nearest, ParamCurve, ParamCurveArclen, ParamCurveArea,
  ParamCurveExtrema, ParamCurveNearest, Point, QuadBez, Rect, Shape, TranslateScale, Vec2,
};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[derive(Clone, Default, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BezPath(Vec<PathEl>);

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathEl {
  MoveTo(Point),
  LineTo(Point),
  QuadTo(Point, Point),
  CurveTo(Point, Point, Point),
  ClosePath,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathSeg {
  Line(Line),
  Quad(QuadBez),
  Cubic(CubicBez),
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply LineIntersection coordinates and curve parameters as f64"
  )
)]
#[derive(Debug, Clone, Copy)]
pub struct LineIntersection {
  pub line_t: f64,

  pub segment_t: f64,
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply MinDistance coordinates and curve parameters as f64"
  )
)]
pub struct MinDistance {
  pub distance: f64,
  pub t1: f64,
  pub t2: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "BezPath preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "BezPath preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
impl BezPath {
  #[inline(always)]
  #[must_use]
  pub fn new() -> BezPath {
    BezPath::default()
  }

  #[must_use]
  pub fn with_capacity(capacity: NativeSize) -> BezPath {
    BezPath(Vec::with_capacity(capacity.min(4096)))
  }

  #[must_use]
  pub fn from_vec(v: Vec<PathEl>) -> BezPath {
    assert!(
      matches!(v.first(), None | Some(PathEl::MoveTo(_))),
      "BezPath must begin with MoveTo"
    );
    BezPath(v)
  }

  pub fn pop(&mut self) -> Option<PathEl> {
    self.0.pop()
  }

  pub fn push(&mut self, el: PathEl) {
    assert!(
      matches!(
        (self.0.first(), el),
        (Some(_), _) | (None, PathEl::MoveTo(_))
      ),
      "uninitialized subpath (missing MoveTo)"
    );
    self.0.push(el);
  }

  pub fn move_to<P: Into<Point>>(&mut self, p: P) {
    self.push(PathEl::MoveTo(Into::<crate::Point>::into(p)));
  }

  pub fn line_to<P: Into<Point>>(&mut self, p: P) {
    self.push(PathEl::LineTo(Into::<crate::Point>::into(p)));
  }

  pub fn quad_to<P: Into<Point>>(&mut self, p1: P, p2: P) {
    self.push(PathEl::QuadTo(
      Into::<crate::Point>::into(p1),
      Into::<crate::Point>::into(p2),
    ));
  }

  pub fn curve_to<P: Into<Point>>(&mut self, p1: P, p2: P, p3: P) {
    self.push(PathEl::CurveTo(
      Into::<crate::Point>::into(p1),
      Into::<crate::Point>::into(p2),
      Into::<crate::Point>::into(p3),
    ));
  }

  pub fn close_path(&mut self) {
    self.push(PathEl::ClosePath);
  }

  #[inline(always)]
  #[must_use]
  pub fn into_elements(self) -> Vec<PathEl> {
    self.0
  }

  #[inline(always)]
  #[must_use]
  pub fn elements(&self) -> &[PathEl] {
    &self.0
  }

  #[inline(always)]
  pub fn elements_mut(&mut self) -> &mut [PathEl] {
    &mut self.0
  }

  #[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
  pub fn iter(&self) -> impl Iterator<Item = PathEl> + Clone + '_ {
    self.0.iter().copied()
  }

  #[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
  pub fn segments(&self) -> impl Iterator<Item = PathSeg> + Clone + '_ {
    segments(self.iter())
  }

  pub fn truncate(&mut self, len: NativeSize) {
    self.0.truncate(len);
  }

  #[must_use]
  pub fn get_seg(&self, ix: NativeSize) -> Option<PathSeg> {
    let (before, tail) = self.0.split_at_checked(ix)?;
    let &element = tail.first()?;
    Self::segment_after(before, element)
  }

  #[must_use]
  fn segment_after(before: &[PathEl], element: PathEl) -> Option<PathSeg> {
    let last = Self::position_after(before)?;
    let start = match element {
      PathEl::ClosePath => Self::contour_start(before)?,
      PathEl::MoveTo(_) | PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) => last,
    };
    let Ok(next) = Cursor::handle(
      Cursor::Contour { start, last },
      console_core_curve_geometry::traversal::Command::from(element),
    );
    next.effect.map(PathSeg::from)
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self
      .0
      .iter()
      .all(|el| matches!(el, PathEl::MoveTo(..) | PathEl::ClosePath))
  }

  pub fn apply_affine(&mut self, affine: Affine) {
    for el in self.0.iter_mut() {
      *el = affine * (*el);
    }
  }

  #[inline]
  #[must_use]
  pub fn is_finite(&self) -> bool {
    self.0.iter().all(|v| v.is_finite())
  }

  #[inline]
  #[must_use]
  pub fn is_nan(&self) -> bool {
    self.0.iter().any(|v| v.is_nan())
  }

  #[must_use]
  pub fn control_box(&self) -> Rect {
    let bounds = self
      .iter()
      .flat_map(PathEl::control_points)
      .flatten()
      .map(|p| Rect::from_points(p, p))
      .reduce(|a, b| a.union(b));

    match bounds {
      Some(rect) => rect,
      None => Rect::default(),
    }
  }

  #[must_use]
  pub fn current_position(&self) -> Option<Point> {
    let (last, before) = self.0.split_last()?;

    match last.end_point() {
      Some(point) => Some(point),
      None => before
        .iter()
        .rev()
        .take_while(|el| !matches!(el, PathEl::ClosePath))
        .last()
        .and_then(PathEl::end_point),
    }
  }

  #[must_use]
  fn position_after(elements: &[PathEl]) -> Option<Point> {
    let last = elements.last()?;

    match last.end_point() {
      Some(point) => Some(point),
      None => Self::contour_start(elements),
    }
  }

  #[must_use]
  fn contour_start(elements: &[PathEl]) -> Option<Point> {
    elements.iter().rev().find_map(|el| match el {
      PathEl::MoveTo(point) => Some(*point),
      PathEl::ClosePath | PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) => None,
    })
  }

  #[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
  pub fn subpaths(&self) -> impl Iterator<Item = &[PathEl]> {
    self
      .elements()
      .chunk_by(|_, next| !matches!(next, PathEl::MoveTo(_)))
  }

  #[must_use]
  pub fn reverse_subpaths(&self) -> BezPath {
    let mut reversed = BezPath(Vec::with_capacity(self.0.len()));

    for path in self.subpaths() {
      match path {
        [PathEl::MoveTo(start), rest @ ..] => {
          let Ok(()) = reverse_subpath(*start, rest, &mut reversed);
        }
        []
        | [
          PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) | PathEl::ClosePath,
          ..,
        ] => {}
      }
    }

    reversed
  }
}

fn reverse_subpath(start: Point, path: &[PathEl], reversed: &mut BezPath) -> Result<(), Never> {
  match path {
    [] => reversed.move_to(start),
    [_, ..] => {
      for run in path.split_inclusive(|el| matches!(el, PathEl::ClosePath)) {
        match run {
          [edges @ .., PathEl::ClosePath] => {
            let Ok(()) = reverse_edges(start, edges, reversed);
            reversed.close_path();
          }
          _ => {
            let Ok(()) = reverse_edges(start, run, reversed);
          }
        }
      }
    }
  }

  Ok(())
}

fn reverse_edges(start: Point, edges: &[PathEl], reversed: &mut BezPath) -> Result<(), Never> {
  let end = match edges.last().and_then(PathEl::end_point) {
    Some(point) => point,
    None => start,
  };
  reversed.move_to(end);
  append_reversed(start, edges, reversed)
}

pub(crate) fn append_reversed(
  start: Point,
  edges: &[PathEl],
  reversed: &mut BezPath,
) -> Result<(), Never> {
  let previous = edges
    .iter()
    .rev()
    .skip(1)
    .flat_map(PathEl::end_point)
    .chain(core::iter::once(start));

  for (&edge, from) in edges.iter().rev().zip(previous) {
    match edge {
      PathEl::LineTo(_) => reversed.line_to(from),
      PathEl::QuadTo(a, _) => reversed.quad_to(a, from),
      PathEl::CurveTo(a, b, _) => reversed.curve_to(b, a, from),
      PathEl::MoveTo(_) | PathEl::ClosePath => {}
    }
  }

  Ok(())
}

impl FromIterator<PathEl> for BezPath {
  fn from_iter<T: IntoIterator<Item = PathEl>>(iter: T) -> Self {
    let el_vec: Vec<_> = iter.into_iter().collect();
    BezPath::from_vec(el_vec)
  }
}

impl<'a> IntoIterator for &'a BezPath {
  type Item = PathEl;
  type IntoIter = core::iter::Cloned<core::slice::Iter<'a, PathEl>>;

  fn into_iter(self) -> Self::IntoIter {
    self.elements().iter().cloned()
  }
}

impl IntoIterator for BezPath {
  type Item = PathEl;
  type IntoIter = alloc::vec::IntoIter<PathEl>;

  fn into_iter(self) -> Self::IntoIter {
    self.0.into_iter()
  }
}

impl Extend<PathEl> for BezPath {
  fn extend<I: IntoIterator<Item = PathEl>>(&mut self, iter: I) {
    self.0.extend(iter);
  }
}

const TO_QUAD_TOL: f64 = 0.1;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "flatten preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply flatten coordinates and curve parameters as f64"
  )
)]
pub fn flatten(
  path: impl IntoIterator<Item = PathEl>,
  tolerance: f64,
  mut callback: impl FnMut(PathEl),
) {
  let mut previous = None;
  let mut work = FlattenWork {
    tolerance,
    sqrt_tol: tolerance.sqrt(),
    quads: Vec::new(),
  };

  for element in path {
    let Ok(()) = work.emit(previous, element, &mut callback);
    previous = element.end_point();
  }
}

struct FlattenWork<T> {
  tolerance: T,
  sqrt_tol: T,
  quads: Vec<(QuadBez, crate::quadbez::FlattenParams<f64>)>,
}

impl FlattenWork<f64> {
  fn emit(
    &mut self,
    previous: Option<Point>,
    element: PathEl,
    callback: &mut impl FnMut(PathEl),
  ) -> Result<(), Never> {
    match (previous, element) {
      (_, PathEl::MoveTo(_) | PathEl::LineTo(_) | PathEl::ClosePath) => callback(element),
      (Some(start), PathEl::QuadTo(a, end)) => {
        let Ok(()) = self.quadratic(QuadBez::new(start, a, end), callback);
      }
      (Some(start), PathEl::CurveTo(a, b, end)) => {
        let Ok(()) = self.cubic(CubicBez::new(start, a, b, end), callback);
      }
      (None, PathEl::QuadTo(..) | PathEl::CurveTo(..)) => {}
    }

    Ok(())
  }

  fn quadratic(&self, curve: QuadBez, callback: &mut impl FnMut(PathEl)) -> Result<(), Never> {
    let Ok(params) = curve.estimate_subdiv(self.sqrt_tol);
    let Ok(count) =
      console_core_number_conversion::toward_zero_u32((0.5 * params.val / self.sqrt_tol).ceil());
    let step = 1.0 / f64::from(count.max(1));

    for i in 1..count {
      let Ok(t) = curve.determine_subdiv_t(&params, f64::from(i) * step);
      callback(PathEl::LineTo(curve.eval(t)));
    }

    callback(PathEl::LineTo(curve.p2));
    Ok(())
  }

  fn cubic(&mut self, curve: CubicBez, callback: &mut impl FnMut(PathEl)) -> Result<(), Never> {
    self.quads.clear();
    let remaining = self.sqrt_tol * (1.0 - TO_QUAD_TOL).sqrt();
    let mut sum = 0.0;

    for (_, _, quad) in curve.to_quads(self.tolerance * TO_QUAD_TOL) {
      let Ok(params) = quad.estimate_subdiv(remaining);
      sum += params.val;
      self.quads.push((quad, params));
    }

    let Ok(count) =
      console_core_number_conversion::toward_zero_u32((0.5 * sum / remaining).ceil());
    let step = sum / f64::from(count.max(1));
    let mut next = 1;
    let mut offset = 0.0;

    for (quad, params) in &self.quads {
      let reciprocal = params.val.recip();

      let first_sample = next;

      'samples: for index in first_sample..=count {
        let target = f64::from(index) * step;

        match target.partial_cmp(&(offset + params.val)) {
          Some(Less) => {}
          Some(Equal | Greater) | None => break 'samples,
        }

        let Ok(t) = quad.determine_subdiv_t(params, (target - offset) * reciprocal);
        callback(PathEl::LineTo(quad.eval(t)));
        next = index.wrapping_add(1);
      }

      offset += params.val;
    }

    callback(PathEl::LineTo(curve.p3));
    Ok(())
  }
}

impl Mul<PathEl> for Affine {
  type Output = PathEl;

  #[inline(always)]
  fn mul(self, other: PathEl) -> PathEl {
    match other {
      PathEl::MoveTo(p) => PathEl::MoveTo(self * p),
      PathEl::LineTo(p) => PathEl::LineTo(self * p),
      PathEl::QuadTo(p1, p2) => PathEl::QuadTo(self * p1, self * p2),
      PathEl::CurveTo(p1, p2, p3) => PathEl::CurveTo(self * p1, self * p2, self * p3),
      PathEl::ClosePath => PathEl::ClosePath,
    }
  }
}

impl Mul<PathSeg> for Affine {
  type Output = PathSeg;

  fn mul(self, other: PathSeg) -> PathSeg {
    match other {
      PathSeg::Line(line) => PathSeg::Line(self * line),
      PathSeg::Quad(quad) => PathSeg::Quad(self * quad),
      PathSeg::Cubic(cubic) => PathSeg::Cubic(self * cubic),
    }
  }
}

impl Mul<BezPath> for Affine {
  type Output = BezPath;

  fn mul(self, other: BezPath) -> BezPath {
    BezPath(other.0.iter().map(|&el| self * el).collect())
  }
}

impl Mul<&BezPath> for Affine {
  type Output = BezPath;

  fn mul(self, other: &BezPath) -> BezPath {
    BezPath(other.0.iter().map(|&el| self * el).collect())
  }
}

impl Mul<PathEl> for TranslateScale {
  type Output = PathEl;

  fn mul(self, other: PathEl) -> PathEl {
    match other {
      PathEl::MoveTo(p) => PathEl::MoveTo(self * p),
      PathEl::LineTo(p) => PathEl::LineTo(self * p),
      PathEl::QuadTo(p1, p2) => PathEl::QuadTo(self * p1, self * p2),
      PathEl::CurveTo(p1, p2, p3) => PathEl::CurveTo(self * p1, self * p2, self * p3),
      PathEl::ClosePath => PathEl::ClosePath,
    }
  }
}

impl Mul<PathSeg> for TranslateScale {
  type Output = PathSeg;

  fn mul(self, other: PathSeg) -> PathSeg {
    match other {
      PathSeg::Line(line) => PathSeg::Line(self * line),
      PathSeg::Quad(quad) => PathSeg::Quad(self * quad),
      PathSeg::Cubic(cubic) => PathSeg::Cubic(self * cubic),
    }
  }
}

impl Mul<BezPath> for TranslateScale {
  type Output = BezPath;

  fn mul(self, other: BezPath) -> BezPath {
    BezPath(other.0.iter().map(|&el| self * el).collect())
  }
}

impl Mul<&BezPath> for TranslateScale {
  type Output = BezPath;

  fn mul(self, other: &BezPath) -> BezPath {
    BezPath(other.0.iter().map(|&el| self * el).collect())
  }
}

pub(crate) fn close_subpaths<I>(
  elements: I,
) -> Result<CloseSubpaths<I::IntoIter>, console_core_never::Never>
where
  I: IntoIterator<Item = PathEl>,
{
  Ok(CloseSubpaths {
    elements: elements.into_iter(),
    state: CloseSubpathState::Start,
  })
}

#[derive(Clone)]
pub(crate) struct CloseSubpaths<I: Iterator<Item = PathEl>> {
  elements: I,
  state: CloseSubpathState,
}

#[derive(Clone)]
enum CloseSubpathState {
  Start,
  InSubpath,
  ClosedLast,
  PendingMoveTo(Point),
}

impl<I: Iterator<Item = PathEl>> CloseSubpaths<I> {
  fn begin(&mut self) -> Result<Option<PathEl>, Never> {
    let el = self.elements.next();

    match crate::decision::CriterionMet::from(matches!(el, Some(PathEl::ClosePath) | None)) {
      crate::decision::CriterionMet::Unsatisfied => {
        self.state = CloseSubpathState::InSubpath;
      }
      crate::decision::CriterionMet::Satisfied => {}
    }

    Ok(el)
  }

  fn advance(&mut self) -> Result<Option<PathEl>, Never> {
    let el = self.elements.next();

    Ok(match el {
      None => {
        self.state = CloseSubpathState::ClosedLast;
        Some(PathEl::ClosePath)
      }
      Some(PathEl::MoveTo(point)) => {
        self.state = CloseSubpathState::PendingMoveTo(point);
        Some(PathEl::ClosePath)
      }
      Some(PathEl::ClosePath) => {
        self.state = CloseSubpathState::Start;
        el
      }
      Some(PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..)) => el,
    })
  }
}

impl<I: Iterator<Item = PathEl>> Iterator for CloseSubpaths<I> {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let Ok(element) = match self.state {
      CloseSubpathState::Start => self.begin(),
      CloseSubpathState::InSubpath => self.advance(),
      CloseSubpathState::ClosedLast => Ok(None),
      CloseSubpathState::PendingMoveTo(point) => {
        self.state = CloseSubpathState::InSubpath;
        Ok(Some(PathEl::MoveTo(point)))
      }
    };
    element
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "segments preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
pub fn segments<I>(elements: I) -> Segments<I::IntoIter>
where
  I: IntoIterator<Item = PathEl>,
{
  Segments {
    elements: elements.into_iter(),
    cursor: Cursor::Empty,
  }
}

#[derive(Clone)]
pub struct Segments<I: Iterator<Item = PathEl>> {
  elements: I,
  cursor: Cursor,
}

impl<I: Iterator<Item = PathEl>> Iterator for Segments<I> {
  type Item = PathSeg;

  #[inline]
  fn next(&mut self) -> Option<PathSeg> {
    for element in &mut self.elements {
      let Ok(effect) =
        self
          .cursor
          .observe(console_core_curve_geometry::traversal::Command::from(
            element,
          ));

      match effect.map(PathSeg::from) {
        Some(segment) => return Some(segment),
        None => {}
      }
    }

    None
  }
}

impl<I: Iterator<Item = PathEl>> Segments<I> {
  pub(crate) fn perimeter(
    self,
    console_core_curve_geometry::integration::Accuracy(accuracy): console_core_curve_geometry::integration::Accuracy<f64>,
  ) -> Result<f64, console_core_never::Never> {
    Ok(self.map(|seg| seg.arclen(accuracy)).sum())
  }

  pub(crate) fn area(self) -> Result<f64, console_core_never::Never> {
    Ok(self.map(|seg| seg.signed_area()).sum())
  }

  pub(crate) fn winding(self, p: Point) -> Result<i32, console_core_never::Never> {
    Ok(
      self
        .map(|seg| {
          let Ok(result) = seg.winding(p);
          result
        })
        .sum(),
    )
  }

  pub(crate) fn bounding_box(self) -> Result<Rect, console_core_never::Never> {
    let mut bbox: Option<Rect> = None;

    for seg in self {
      let seg_bb = ParamCurveExtrema::bounding_box(&seg);

      match bbox {
        Some(bb) => {
          bbox = Some(bb.union(seg_bb));
        }
        None => {
          bbox = Some(seg_bb);
        }
      }
    }

    Ok(match bbox {
      Some(bounds) => bounds,
      None => Rect::ZERO,
    })
  }
}

impl ParamCurve for PathSeg {
  fn eval(&self, t: f64) -> Point {
    match *self {
      PathSeg::Line(line) => line.eval(t),
      PathSeg::Quad(quad) => quad.eval(t),
      PathSeg::Cubic(cubic) => cubic.eval(t),
    }
  }

  fn subsegment(&self, range: Range<f64>) -> PathSeg {
    match *self {
      PathSeg::Line(line) => PathSeg::Line(line.subsegment(range)),
      PathSeg::Quad(quad) => PathSeg::Quad(quad.subsegment(range)),
      PathSeg::Cubic(cubic) => PathSeg::Cubic(cubic.subsegment(range)),
    }
  }

  fn start(&self) -> Point {
    match *self {
      PathSeg::Line(line) => line.start(),
      PathSeg::Quad(quad) => quad.start(),
      PathSeg::Cubic(cubic) => cubic.start(),
    }
  }

  fn end(&self) -> Point {
    match *self {
      PathSeg::Line(line) => line.end(),
      PathSeg::Quad(quad) => quad.end(),
      PathSeg::Cubic(cubic) => cubic.end(),
    }
  }
}

impl ParamCurveArclen for PathSeg {
  fn arclen(&self, accuracy: f64) -> f64 {
    match *self {
      PathSeg::Line(line) => line.arclen(accuracy),
      PathSeg::Quad(quad) => quad.arclen(accuracy),
      PathSeg::Cubic(cubic) => cubic.arclen(accuracy),
    }
  }

  fn inv_arclen(&self, arclen: f64, accuracy: f64) -> f64 {
    match *self {
      PathSeg::Line(line) => line.inv_arclen(arclen, accuracy),
      PathSeg::Quad(quad) => quad.inv_arclen(arclen, accuracy),
      PathSeg::Cubic(cubic) => cubic.inv_arclen(arclen, accuracy),
    }
  }
}

impl ParamCurveArea for PathSeg {
  fn signed_area(&self) -> f64 {
    match *self {
      PathSeg::Line(line) => line.signed_area(),
      PathSeg::Quad(quad) => quad.signed_area(),
      PathSeg::Cubic(cubic) => cubic.signed_area(),
    }
  }
}

impl ParamCurveNearest for PathSeg {
  fn nearest(&self, p: Point, accuracy: f64) -> Nearest {
    match *self {
      PathSeg::Line(line) => line.nearest(p, accuracy),
      PathSeg::Quad(quad) => quad.nearest(p, accuracy),
      PathSeg::Cubic(cubic) => cubic.nearest(p, accuracy),
    }
  }
}

impl ParamCurveExtrema for PathSeg {
  fn extrema(&self) -> FixedVec<f64, MAX_EXTREMA> {
    match *self {
      PathSeg::Line(line) => line.extrema(),
      PathSeg::Quad(quad) => quad.extrema(),
      PathSeg::Cubic(cubic) => cubic.extrema(),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "PathSeg preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "PathSeg preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply PathSeg coordinates and curve parameters as f64"
  )
)]
impl PathSeg {
  #[must_use]
  pub fn as_path_el(&self) -> PathEl {
    match self {
      PathSeg::Line(line) => PathEl::LineTo(line.p1),
      PathSeg::Quad(q) => PathEl::QuadTo(q.p1, q.p2),
      PathSeg::Cubic(c) => PathEl::CurveTo(c.p1, c.p2, c.p3),
    }
  }

  #[must_use]
  pub fn reverse(&self) -> PathSeg {
    match self {
      PathSeg::Line(Line { p0, p1 }) => PathSeg::Line(Line::new(*p1, *p0)),
      PathSeg::Quad(q) => PathSeg::Quad(QuadBez::new(q.p2, q.p1, q.p0)),
      PathSeg::Cubic(c) => PathSeg::Cubic(CubicBez::new(c.p3, c.p2, c.p1, c.p0)),
    }
  }

  #[must_use]
  pub fn to_cubic(&self) -> CubicBez {
    match *self {
      PathSeg::Line(Line { p0, p1 }) => CubicBez::new(p0, p0, p1, p1),
      PathSeg::Cubic(c) => c,
      PathSeg::Quad(q) => q.raise(),
    }
  }

  fn winding_inner(&self, p: Point) -> Result<i32, Never> {
    let start = self.start();
    let end = self.end();
    let (span, sign) = match end.y.partial_cmp(&start.y) {
      Some(Greater) => (start.y..end.y, -1),
      Some(Less) => (end.y..start.y, 1),
      Some(Equal) | None => return Ok(0),
    };

    match crate::decision::Location::from(span.contains(&p.y)) {
      crate::decision::Location::Outside => Ok(0),
      crate::decision::Location::Inside => self.crossing(p, sign),
    }
  }

  fn crossing(&self, p: Point, sign: i32) -> Result<i32, Never> {
    let start = self.start();
    let end = self.end();
    let mut left = start.x.min(end.x);
    let mut right = start.x.max(end.x);

    for control in self.as_path_el().control_points().into_iter().flatten() {
      left = left.min(control.x);
      right = right.max(control.x);
    }

    match (p.x < left, p.x >= right) {
      (true, _) => Ok(0),
      (false, true) => Ok(sign),
      (false, false) => self.crossing_inside(p, sign),
    }
  }

  fn crossing_inside(&self, p: Point, sign: i32) -> Result<i32, Never> {
    let x = match self {
      PathSeg::Line(line) => {
        let a = line.p1.y - line.p0.y;
        let b = line.p0.x - line.p1.x;
        let c = a * line.p0.x + b * line.p0.y;
        let side = (a * p.x + b * p.y - c) * f64::from(sign);
        return Ok(sign.wrapping_mul(i32::from(side <= 0.0)));
      }
      PathSeg::Quad(quad) => {
        let Ok(t) = quad.solve_monotonic_for_y(p.y);
        quad.eval(t).x
      }
      PathSeg::Cubic(cubic) => {
        let Ok(t) = cubic.solve_monotonic_for_y(p.y);
        cubic.eval(t).x
      }
    };
    Ok(sign.wrapping_mul(i32::from(p.x >= x)))
  }

  fn winding(&self, p: Point) -> Result<i32, console_core_never::Never> {
    Ok(
      self
        .extrema_ranges()
        .into_iter()
        .map(|range| {
          let Ok(result) = self.subsegment(range).winding_inner(p);
          result
        })
        .sum(),
    )
  }

  #[must_use]
  pub fn intersect_line(&self, line: Line) -> FixedVec<LineIntersection, 3> {
    let Ok(result) = match *self {
      PathSeg::Line(segment) => Self::intersect_line_segment(segment, line),
      PathSeg::Quad(quad) => Self::intersect_quad(quad, line),
      PathSeg::Cubic(cubic) => Self::intersect_cubic(cubic, line),
    };
    result
  }

  fn record(result: &mut FixedVec<LineIntersection, 3>, [u, t]: [f64; 2]) -> Result<(), Never> {
    const EPSILON: f64 = 1e-9;

    match (
      (-EPSILON..=1.0 + EPSILON).contains(&t),
      (0.0..=1.0).contains(&u),
    ) {
      (true, true) => {
        let Ok(intersection) = LineIntersection::new(u, t);
        result.push(intersection);
      }
      (false, _) | (_, false) => {}
    }

    Ok(())
  }

  fn intersect_line_segment(l: Line, line: Line) -> Result<FixedVec<LineIntersection, 3>, Never> {
    const EPSILON: f64 = 1e-9;
    let p0 = line.p0;
    let p1 = line.p1;
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let mut result = FixedVec::new();

    let det = dx * (l.p1.y - l.p0.y) - dy * (l.p1.x - l.p0.x);

    match det.abs().partial_cmp(&EPSILON) {
      Some(Less) => {
        return Ok(result);
      }
      Some(Equal | Greater) | None => {}
    }

    let t = dx * (p0.y - l.p0.y) - dy * (p0.x - l.p0.x);

    let t_2 = t / det;

    let u = (l.p0.x - p0.x) * (l.p1.y - l.p0.y) - (l.p0.y - p0.y) * (l.p1.x - l.p0.x);
    let Ok(()) = Self::record(&mut result, [u / det, t_2]);
    Ok(result)
  }

  fn intersect_quad(q: QuadBez, line: Line) -> Result<FixedVec<LineIntersection, 3>, Never> {
    let p0 = line.p0;
    let p1 = line.p1;
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let mut result = FixedVec::new();

    let Ok((px0, px1, px2)) = quadratic_bez_coefs([q.p0.x, q.p1.x, q.p2.x]);
    let Ok((py0, py1, py2)) = quadratic_bez_coefs([q.p0.y, q.p1.y, q.p2.y]);
    let c0 = dy * (px0 - p0.x) - dx * (py0 - p0.y);
    let c1 = dy * px1 - dx * py1;
    let c2 = dy * px2 - dx * py2;
    let invlen2 = (dx * dx + dy * dy).recip();

    for t in solve_quadratic(c0, c1, c2) {
      let x = px0 + t * px1 + t * t * px2;
      let y = py0 + t * py1 + t * t * py2;
      let u = ((x - p0.x) * dx + (y - p0.y) * dy) * invlen2;

      let Ok(()) = Self::record(&mut result, [u, t]);
    }

    Ok(result)
  }

  fn intersect_cubic(c: CubicBez, line: Line) -> Result<FixedVec<LineIntersection, 3>, Never> {
    let p0 = line.p0;
    let p1 = line.p1;
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let mut result = FixedVec::new();

    let Ok((px0, px1, px2, px3)) = cubic_bez_coefs([c.p0.x, c.p1.x, c.p2.x, c.p3.x]);
    let Ok((py0, py1, py2, py3)) = cubic_bez_coefs([c.p0.y, c.p1.y, c.p2.y, c.p3.y]);
    let c0 = dy * (px0 - p0.x) - dx * (py0 - p0.y);
    let c1 = dy * px1 - dx * py1;
    let c2 = dy * px2 - dx * py2;
    let c3 = dy * px3 - dx * py3;
    let invlen2 = (dx * dx + dy * dy).recip();

    for t in solve_cubic(c0, c1, c2, c3) {
      let x = px0 + t * px1 + t * t * px2 + t * t * t * px3;
      let y = py0 + t * py1 + t * t * py2 + t * t * t * py3;
      let u = ((x - p0.x) * dx + (y - p0.y) * dy) * invlen2;

      let Ok(()) = Self::record(&mut result, [u, t]);
    }

    Ok(result)
  }

  #[inline]
  #[must_use]
  pub fn is_finite(&self) -> bool {
    match self {
      PathSeg::Line(line) => line.is_finite(),
      PathSeg::Quad(quad_bez) => quad_bez.is_finite(),
      PathSeg::Cubic(cubic_bez) => cubic_bez.is_finite(),
    }
  }

  #[inline]
  #[must_use]
  pub fn is_nan(&self) -> bool {
    match self {
      PathSeg::Line(line) => line.is_nan(),
      PathSeg::Quad(quad_bez) => quad_bez.is_nan(),
      PathSeg::Cubic(cubic_bez) => cubic_bez.is_nan(),
    }
  }

  #[inline]
  fn as_vec2_vec(&self) -> Result<FixedVec<Vec2, 4>, console_core_never::Never> {
    let mut a = FixedVec::new();

    match self {
      PathSeg::Line(l) => {
        a.push(l.p0.to_vec2());
        a.push(l.p1.to_vec2());
      }
      PathSeg::Quad(q) => {
        a.push(q.p0.to_vec2());
        a.push(q.p1.to_vec2());
        a.push(q.p2.to_vec2());
      }
      PathSeg::Cubic(c) => {
        a.push(c.p0.to_vec2());
        a.push(c.p1.to_vec2());
        a.push(c.p2.to_vec2());
        a.push(c.p3.to_vec2());
      }
    }

    Ok(a)
  }

  #[must_use]
  pub fn min_dist(&self, other: PathSeg, accuracy: f64) -> MinDistance {
    let Ok(first) = self.as_vec2_vec();
    let Ok(second) = other.as_vec2_vec();
    let Ok((distance, t1, t2)) = crate::mindist::min_dist_param(
      [&first, &second],
      console_core_curve_geometry::integration::Accuracy(accuracy),
    );
    MinDistance {
      distance: distance.sqrt(),
      t1,
      t2,
    }
  }

  pub(crate) fn tangents(&self) -> Result<(Vec2, Vec2), console_core_never::Never> {
    let chord = self.end() - self.start();

    match self {
      PathSeg::Line(_) => Ok((chord, chord)),
      PathSeg::Quad(q) => {
        let Ok(first) = Self::tangent([q.p1 - q.p0], chord);
        let Ok(last) = Self::tangent([q.p2 - q.p1], chord);
        Ok((first, last))
      }
      PathSeg::Cubic(c) => {
        let Ok(first) = Self::tangent([c.p1 - c.p0, c.p2 - c.p0], chord);
        let Ok(last) = Self::tangent([c.p3 - c.p2, c.p3 - c.p1], chord);
        Ok((first, last))
      }
    }
  }

  fn tangent(candidates: impl IntoIterator<Item = Vec2>, chord: Vec2) -> Result<Vec2, Never> {
    match candidates
      .into_iter()
      .find(|direction| direction.hypot2() > 1e-12)
    {
      Some(direction) => Ok(direction),
      None => Ok(chord),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "LineIntersection preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "LineIntersection preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call LineIntersection with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply LineIntersection coordinates and curve parameters as f64"
  )
)]
impl LineIntersection {
  #[inline(always)]
  fn new(line_t: f64, segment_t: f64) -> Result<Self, console_core_never::Never> {
    Ok(LineIntersection { line_t, segment_t })
  }

  #[inline]
  #[must_use]
  pub fn is_finite(self) -> bool {
    matches!(
      (self.line_t.is_finite(), self.segment_t.is_finite()),
      (true, true)
    )
  }

  #[inline]
  #[must_use]
  pub fn is_nan(self) -> bool {
    !matches!(
      (self.line_t.is_nan(), self.segment_t.is_nan()),
      (false, false)
    )
  }
}

fn quadratic_bez_coefs(
  [x0, x1, x2]: [f64; 3],
) -> Result<(f64, f64, f64), console_core_never::Never> {
  let p0 = x0;
  let p1 = 2.0 * x1 - 2.0 * x0;
  let p2 = x2 - 2.0 * x1 + x0;
  Ok((p0, p1, p2))
}

fn cubic_bez_coefs(
  [x0, x1, x2, x3]: [f64; 4],
) -> Result<(f64, f64, f64, f64), console_core_never::Never> {
  let p0 = x0;
  let p1 = 3.0 * x1 - 3.0 * x0;
  let p2 = 3.0 * x2 - 6.0 * x1 + 3.0 * x0;
  let p3 = x3 - 3.0 * x2 + 3.0 * x1 - x0;
  Ok((p0, p1, p2, p3))
}

impl From<CubicBez> for PathSeg {
  #[inline(always)]
  fn from(cubic_bez: CubicBez) -> PathSeg {
    PathSeg::Cubic(cubic_bez)
  }
}

impl From<Line> for PathSeg {
  #[inline(always)]
  fn from(line: Line) -> PathSeg {
    PathSeg::Line(line)
  }
}

impl From<QuadBez> for PathSeg {
  #[inline(always)]
  fn from(quad_bez: QuadBez) -> PathSeg {
    PathSeg::Quad(quad_bez)
  }
}

impl Shape for BezPath {
  type PathElementsIter<'iter> = core::iter::Copied<core::slice::Iter<'iter, PathEl>>;

  fn path_elements(&self, _tolerance: f64) -> Self::PathElementsIter<'_> {
    self.0.iter().copied()
  }

  fn to_path(&self, _tolerance: f64) -> BezPath {
    self.clone()
  }

  #[inline(always)]
  fn into_path(self, _tolerance: f64) -> BezPath {
    self
  }

  fn area(&self) -> f64 {
    self.elements().area()
  }

  fn perimeter(&self, accuracy: f64) -> f64 {
    self.elements().perimeter(accuracy)
  }

  fn winding(&self, pt: Point) -> i32 {
    self.elements().winding(pt)
  }

  fn bounding_box(&self) -> Rect {
    self.elements().bounding_box()
  }

  #[inline(always)]
  fn as_path_slice(&self) -> Option<&[PathEl]> {
    Some(&self.0)
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "PathEl preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "PathEl preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
impl PathEl {
  #[must_use]
  fn control_points(self) -> [Option<Point>; 3] {
    match self {
      Self::MoveTo(p) | Self::LineTo(p) => [Some(p), None, None],
      Self::QuadTo(p, q) => [Some(p), Some(q), None],
      Self::CurveTo(p, q, r) => [Some(p), Some(q), Some(r)],
      Self::ClosePath => [None; 3],
    }
  }

  #[inline]
  #[must_use]
  pub fn is_finite(&self) -> bool {
    match self {
      PathEl::MoveTo(p) => p.is_finite(),
      PathEl::LineTo(p) => p.is_finite(),
      PathEl::QuadTo(p, p2) => matches!((p.is_finite(), p2.is_finite()), (true, true)),
      PathEl::CurveTo(p, p2, p3) => matches!(
        (p.is_finite(), p2.is_finite(), p3.is_finite()),
        (true, true, true)
      ),
      PathEl::ClosePath => true,
    }
  }

  #[inline]
  #[must_use]
  pub fn is_nan(&self) -> bool {
    match self {
      PathEl::MoveTo(p) => p.is_nan(),
      PathEl::LineTo(p) => p.is_nan(),
      PathEl::QuadTo(p, p2) => !matches!((p.is_nan(), p2.is_nan()), (false, false)),
      PathEl::CurveTo(p, p2, p3) => !matches!(
        (p.is_nan(), p2.is_nan(), p3.is_nan()),
        (false, false, false)
      ),
      PathEl::ClosePath => false,
    }
  }

  #[must_use]
  pub fn end_point(&self) -> Option<Point> {
    match self {
      PathEl::MoveTo(p) => Some(*p),
      PathEl::LineTo(p1) => Some(*p1),
      PathEl::QuadTo(_, p2) => Some(*p2),
      PathEl::CurveTo(_, _, p3) => Some(*p3),
      PathEl::ClosePath => None,
    }
  }
}

impl<'a> Shape for &'a [PathEl] {
  type PathElementsIter<'iter>
    = core::iter::Copied<core::slice::Iter<'a, PathEl>>
  where
    'a: 'iter;

  #[inline]
  fn path_elements(&self, _tolerance: f64) -> Self::PathElementsIter<'_> {
    self.iter().copied()
  }

  fn to_path(&self, _tolerance: f64) -> BezPath {
    BezPath::from_vec(self.to_vec())
  }

  fn area(&self) -> f64 {
    {
      let Ok(result) = segments(self.iter().copied()).area();
      result
    }
  }

  fn perimeter(&self, accuracy: f64) -> f64 {
    {
      let Ok(result) = segments(self.iter().copied())
        .perimeter(console_core_curve_geometry::integration::Accuracy(accuracy));
      result
    }
  }

  fn winding(&self, pt: Point) -> i32 {
    {
      let Ok(result) = segments(self.iter().copied()).winding(pt);
      result
    }
  }

  fn bounding_box(&self) -> Rect {
    {
      let Ok(result) = segments(self.iter().copied()).bounding_box();
      result
    }
  }

  #[inline(always)]
  fn as_path_slice(&self) -> Option<&[PathEl]> {
    Some(self)
  }
}

impl<const N: usize> Shape for [PathEl; N] {
  type PathElementsIter<'iter> = core::iter::Copied<core::slice::Iter<'iter, PathEl>>;

  #[inline]
  fn path_elements(&self, _tolerance: f64) -> Self::PathElementsIter<'_> {
    self.iter().copied()
  }

  fn to_path(&self, _tolerance: f64) -> BezPath {
    BezPath::from_vec(self.to_vec())
  }

  fn area(&self) -> f64 {
    {
      let Ok(result) = segments(self.iter().copied()).area();
      result
    }
  }

  fn perimeter(&self, accuracy: f64) -> f64 {
    {
      let Ok(result) = segments(self.iter().copied())
        .perimeter(console_core_curve_geometry::integration::Accuracy(accuracy));
      result
    }
  }

  fn winding(&self, pt: Point) -> i32 {
    {
      let Ok(result) = segments(self.iter().copied()).winding(pt);
      result
    }
  }

  fn bounding_box(&self) -> Rect {
    {
      let Ok(result) = segments(self.iter().copied()).bounding_box();
      result
    }
  }

  #[inline(always)]
  fn as_path_slice(&self) -> Option<&[PathEl]> {
    Some(self)
  }
}

pub struct PathSegIter {
  seg: PathSeg,
  ix: u8,
}

impl Shape for PathSeg {
  type PathElementsIter<'iter> = PathSegIter;

  #[inline(always)]
  fn path_elements(&self, _tolerance: f64) -> PathSegIter {
    PathSegIter { seg: *self, ix: 0 }
  }

  fn area(&self) -> f64 {
    self.signed_area()
  }

  #[inline]
  fn perimeter(&self, accuracy: f64) -> f64 {
    self.arclen(accuracy)
  }

  #[inline(always)]
  fn winding(&self, _pt: Point) -> i32 {
    0
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    ParamCurveExtrema::bounding_box(self)
  }

  fn as_line(&self) -> Option<Line> {
    match self {
      PathSeg::Line(line) => Some(*line),
      PathSeg::Quad(_) | PathSeg::Cubic(_) => None,
    }
  }
}

impl Iterator for PathSegIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let next = self.ix.checked_add(1)?;
    self.ix = next;

    match self.ix {
      1 => Some(PathEl::MoveTo(self.seg.start())),
      2 => Some(self.seg.as_path_el()),
      _ => None,
    }
  }
}

#[cfg(test)]
mod tests {
  use crate::{Circle, DEFAULT_ACCURACY};
  use alloc::vec;

  use super::*;

  fn assert_approx_eq(
    AssertApproxEqArguments { x, y }: AssertApproxEqArguments<f64>,
  ) -> Result<(), console_core_never::Never> {
    assert!((x - y).abs() < 1e-8, "{x} != {y}");
    Ok(())
  }

  struct AssertApproxEqArguments<T> {
    x: T,
    y: T,
  }

  #[test]
  #[should_panic(expected = "uninitialized subpath")]
  fn test_elements_to_segments_starts_on_closepath() {
    let mut path = BezPath::new();
    path.close_path();
    path.segments().next();
  }

  #[test]
  fn test_elements_to_segments_closepath_refers_to_last_moveto() {
    let mut path = BezPath::new();
    path.move_to((5.0, 5.0));
    path.line_to((15.0, 15.0));
    path.move_to((10.0, 10.0));
    path.line_to((15.0, 15.0));
    path.close_path();
    assert_eq!(
      path.segments().last().as_ref(),
      Some(&crate::PathSeg::from(Line::new((15.0, 15.0), (10.0, 10.0)))),
    );
  }

  #[test]
  #[should_panic(expected = "uninitialized subpath")]
  fn test_must_not_start_on_quad() {
    let mut path = BezPath::new();
    path.quad_to((5.0, 5.0), (10.0, 10.0));
    path.line_to((15.0, 15.0));
    path.close_path();
  }

  #[test]
  fn test_intersect_line() -> Result<(), &'static str> {
    let h_line = Line::new((0.0, 0.0), (100.0, 0.0));
    let v_line = Line::new((10.0, -10.0), (10.0, 10.0));
    let hits = PathSeg::Line(h_line).intersect_line(v_line);
    let intersection = hits.first().ok_or("missing line intersection")?;
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: intersection.segment_t,
      y: 0.1,
    });
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: intersection.line_t,
      y: 0.5,
    });

    let left_line = Line::new((-10.0, -10.0), (-10.0, 10.0));
    assert!(PathSeg::Line(h_line).intersect_line(left_line).is_empty());

    let right_line = Line::new((10.0, 10.0), (10.0, 20.0));
    assert!(PathSeg::Line(h_line).intersect_line(right_line).is_empty());
    Ok(())
  }

  #[test]
  fn test_intersect_qad() -> Result<(), &'static str> {
    let q = QuadBez::new((0.0, -10.0), (10.0, 20.0), (20.0, -10.0));
    let v_line = Line::new((10.0, -10.0), (10.0, 10.0));
    assert_eq!(PathSeg::Quad(q).intersect_line(v_line).len(), 1);
    let hits = PathSeg::Quad(q).intersect_line(v_line);
    let intersection = hits.first().ok_or("missing line intersection")?;
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: intersection.segment_t,
      y: 0.5,
    });
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: intersection.line_t,
      y: 0.75,
    });

    let h_line = Line::new((0.0, 0.0), (100.0, 0.0));
    assert_eq!(PathSeg::Quad(q).intersect_line(h_line).len(), 2);
    Ok(())
  }

  #[test]
  fn test_intersect_cubic() -> Result<(), &'static str> {
    let c = CubicBez::new((0.0, -10.0), (10.0, 20.0), (20.0, -20.0), (30.0, 10.0));
    let v_line = Line::new((10.0, -10.0), (10.0, 10.0));
    assert_eq!(PathSeg::Cubic(c).intersect_line(v_line).len(), 1);
    let hits = PathSeg::Cubic(c).intersect_line(v_line);
    let intersection = hits.first().ok_or("missing line intersection")?;
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: intersection.segment_t,
      y: 0.333333333,
    });
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: intersection.line_t,
      y: 0.592592592,
    });

    let h_line = Line::new((0.0, 0.0), (100.0, 0.0));
    assert_eq!(PathSeg::Cubic(c).intersect_line(h_line).len(), 3);
    Ok(())
  }

  #[test]
  fn test_contains() {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((1.0, 1.0));
    path.line_to((2.0, 0.0));
    path.close_path();
    assert_eq!(path.winding(Point::new(1.0, 0.5)), -1);
    assert!(path.contains(Point::new(1.0, 0.5)));
  }

  #[test]
  fn indexed_segments_agree_after_repeated_close() {
    let mut path = BezPath::new();
    path.move_to((1., 1.));
    path.line_to((2., 1.));
    path.close_path();
    path.close_path();
    path.line_to((3., 3.));
    assert!(path.segments().eq((0..5).flat_map(|i| path.get_seg(i))));
  }

  #[test]
  fn test_get_seg() {
    let circle = Circle::new((10.0, 10.0), 2.0).to_path(DEFAULT_ACCURACY);
    let segments = circle.path_segments(DEFAULT_ACCURACY).collect::<Vec<_>>();
    let get_segs = (1..circle.elements().len())
      .map_while(|i| circle.get_seg(i))
      .collect::<Vec<_>>();
    assert_eq!(segments, get_segs);
  }

  #[test]
  fn test_control_box() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M200,300 C50,50 350,50 200,300")?;
    assert_eq!(Rect::new(50.0, 50.0, 350.0, 300.0), path.control_box());
    assert!(path.control_box().area() > path.bounding_box().area());
    Ok(())
  }

  #[test]
  fn test_subpaths() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M10,10 L0,10 L0,0 L10,0 Z M100,100 M30,0 Q35,10,40,0 L30,0")?;
    let first = BezPath::from_svg("M10,10 L0,10 L0,0 L10,0 Z")?;
    let second = BezPath::from_svg("M100,100")?;
    let third = BezPath::from_svg("M30,0 Q35,10,40,0 L30,0")?;
    assert_eq!(
      vec![first, second, third,],
      path
        .subpaths()
        .map(|sp| BezPath::from_vec(sp.to_vec()))
        .collect::<Vec<_>>()
    );
    Ok(())
  }

  #[test]
  fn test_reverse_unclosed() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M10,10 Q40,40 60,10 L100,10 C125,10 150,50 125,60")?;
    let reversed = path.reverse_subpaths();
    assert_eq!(
      "M125,60 C150,50 125,10 100,10 L60,10 Q40,40 10,10",
      reversed.to_svg()
    );
    Ok(())
  }

  #[test]
  fn test_reverse_closed_triangle() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M100,100 L150,200 L50,200 Z")?;
    let reversed = path.reverse_subpaths();
    assert_eq!("M50,200 L150,200 L100,100 Z", reversed.to_svg());
    Ok(())
  }

  #[test]
  fn test_reverse_closed_shape() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg(
      "M125,100 Q200,150 175,300 C150,150 50,150 25,300 Q0,150 75,100 L100,50 Z",
    )?;
    let reversed = path.reverse_subpaths();
    assert_eq!(
      "M100,50 L75,100 Q0,150 25,300 C50,150 150,150 175,300 Q200,150 125,100 Z",
      reversed.to_svg()
    );
    Ok(())
  }

  #[test]
  fn test_reverse_multiple_subpaths() -> Result<(), crate::SvgParseError> {
    let svg = "M10,10 Q40,40 60,10 L100,10 C125,10 150,50 125,60 M100,100 L150,200 L50,200 Z M125,100 Q200,150 175,300 C150,150 50,150 25,300 Q0,150 75,100 L100,50 Z";
    let expected_svg = "M125,60 C150,50 125,10 100,10 L60,10 Q40,40 10,10 M50,200 L150,200 L100,100 Z M100,50 L75,100 Q0,150 25,300 C50,150 150,150 175,300 Q200,150 125,100 Z";
    let path = BezPath::from_svg(svg)?;
    let reversed = path.reverse_subpaths();
    assert_eq!(expected_svg, reversed.to_svg());
    Ok(())
  }

  #[test]
  fn test_reverse_lines() {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((1.0, 1.0));
    path.line_to((2.0, 2.0));
    path.line_to((3.0, 3.0));
    path.close_path();
    let rev = path.reverse_subpaths();
    assert_eq!("M3,3 L2,2 L1,1 L0,0 Z", rev.to_svg());
  }

  #[test]
  fn test_reverse_multiple_moves() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((2.0, 2.0))),
        PathEl::MoveTo(crate::Point::from((3.0, 3.0))),
        PathEl::ClosePath,
        PathEl::MoveTo(crate::Point::from((4.0, 4.0))),
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((2.0, 2.0))),
        PathEl::MoveTo(crate::Point::from((3.0, 3.0))),
        PathEl::ClosePath,
        PathEl::MoveTo(crate::Point::from((4.0, 4.0))),
      ],
    );
  }

  #[test]
  fn test_reverse_closed_last_line_not_on_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((2.0, 2.0))),
        PathEl::LineTo(crate::Point::from((3.0, 3.0))),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((3.0, 3.0))),
        PathEl::LineTo(crate::Point::from((2.0, 2.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_last_line_overlaps_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((2.0, 2.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((2.0, 2.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_duplicate_line_following_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((2.0, 2.0))),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((2.0, 2.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_two_lines() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_last_curve_overlaps_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::CurveTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
        ),
        PathEl::CurveTo(
          crate::Point::from((4.0, 4.0)),
          crate::Point::from((5.0, 5.0)),
          crate::Point::from((0.0, 0.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::CurveTo(
          crate::Point::from((5.0, 5.0)),
          crate::Point::from((4.0, 4.0)),
          crate::Point::from((3.0, 3.0)),
        ),
        PathEl::CurveTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((0.0, 0.0)),
        ),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_last_curve_not_on_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::CurveTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
        ),
        PathEl::CurveTo(
          crate::Point::from((4.0, 4.0)),
          crate::Point::from((5.0, 5.0)),
          crate::Point::from((6.0, 6.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((6.0, 6.0))),
        PathEl::CurveTo(
          crate::Point::from((5.0, 5.0)),
          crate::Point::from((4.0, 4.0)),
          crate::Point::from((3.0, 3.0)),
        ),
        PathEl::CurveTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((0.0, 0.0)),
        ),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_line_curve_line() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::CurveTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((4.0, 4.0)),
        ),
        PathEl::CurveTo(
          crate::Point::from((5.0, 5.0)),
          crate::Point::from((6.0, 6.0)),
          crate::Point::from((7.0, 7.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((7.0, 7.0))),
        PathEl::CurveTo(
          crate::Point::from((6.0, 6.0)),
          crate::Point::from((5.0, 5.0)),
          crate::Point::from((4.0, 4.0)),
        ),
        PathEl::CurveTo(
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
        ),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_last_quad_overlaps_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::QuadTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((2.0, 2.0)),
        ),
        PathEl::QuadTo(
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((0.0, 0.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::QuadTo(
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((2.0, 2.0)),
        ),
        PathEl::QuadTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((0.0, 0.0)),
        ),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_last_quad_not_on_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::QuadTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((2.0, 2.0)),
        ),
        PathEl::QuadTo(
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((4.0, 4.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((4.0, 4.0))),
        PathEl::QuadTo(
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((2.0, 2.0)),
        ),
        PathEl::QuadTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((0.0, 0.0)),
        ),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_closed_line_quad_line() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::QuadTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((3.0, 3.0))),
        PathEl::QuadTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
        ),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_empty() {
    let Ok(()) = reverse_test_helper(vec![], vec![]);
  }

  #[test]
  fn test_reverse_single_point() {
    let Ok(()) = reverse_test_helper(
      vec![PathEl::MoveTo(crate::Point::from((0.0, 0.0)))],
      vec![PathEl::MoveTo(crate::Point::from((0.0, 0.0)))],
    );
  }

  #[test]
  fn test_reverse_single_point_closed() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_single_line_open() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((1.0, 1.0))),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
      ],
    );
  }

  #[test]
  fn test_reverse_single_curve_open() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::CurveTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
        ),
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((3.0, 3.0))),
        PathEl::CurveTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((0.0, 0.0)),
        ),
      ],
    );
  }

  #[test]
  fn test_reverse_curve_line_open() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::CurveTo(
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
        ),
        PathEl::LineTo(crate::Point::from((4.0, 4.0))),
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((4.0, 4.0))),
        PathEl::LineTo(crate::Point::from((3.0, 3.0))),
        PathEl::CurveTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
          crate::Point::from((0.0, 0.0)),
        ),
      ],
    );
  }

  #[test]
  fn test_reverse_line_curve_open() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((1.0, 1.0))),
        PathEl::CurveTo(
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((4.0, 4.0)),
        ),
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((4.0, 4.0))),
        PathEl::CurveTo(
          crate::Point::from((3.0, 3.0)),
          crate::Point::from((2.0, 2.0)),
          crate::Point::from((1.0, 1.0)),
        ),
        PathEl::LineTo(crate::Point::from((0.0, 0.0))),
      ],
    );
  }

  #[test]
  fn test_reverse_duplicate_point_after_move() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((848.0, 348.0))),
        PathEl::LineTo(crate::Point::from((848.0, 348.0))),
        PathEl::QuadTo(
          crate::Point::from((848.0, 526.0)),
          crate::Point::from((449.0, 704.0)),
        ),
        PathEl::QuadTo(
          crate::Point::from((848.0, 171.0)),
          crate::Point::from((848.0, 348.0)),
        ),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((848.0, 348.0))),
        PathEl::QuadTo(
          crate::Point::from((848.0, 171.0)),
          crate::Point::from((449.0, 704.0)),
        ),
        PathEl::QuadTo(
          crate::Point::from((848.0, 526.0)),
          crate::Point::from((848.0, 348.0)),
        ),
        PathEl::LineTo(crate::Point::from((848.0, 348.0))),
        PathEl::ClosePath,
      ],
    );
  }

  #[test]
  fn test_reverse_duplicate_point_at_end() {
    let Ok(()) = reverse_test_helper(
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 651.0))),
        PathEl::LineTo(crate::Point::from((0.0, 101.0))),
        PathEl::LineTo(crate::Point::from((0.0, 101.0))),
        PathEl::LineTo(crate::Point::from((0.0, 651.0))),
        PathEl::LineTo(crate::Point::from((0.0, 651.0))),
        PathEl::ClosePath,
      ],
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 651.0))),
        PathEl::LineTo(crate::Point::from((0.0, 651.0))),
        PathEl::LineTo(crate::Point::from((0.0, 101.0))),
        PathEl::LineTo(crate::Point::from((0.0, 101.0))),
        PathEl::LineTo(crate::Point::from((0.0, 651.0))),
        PathEl::ClosePath,
      ],
    );
  }

  fn reverse_test_helper(
    contour: Vec<PathEl>,
    expected: Vec<PathEl>,
  ) -> Result<(), console_core_never::Never> {
    assert_eq!(BezPath(contour).reverse_subpaths().0, expected);
    Ok(())
  }

  #[test]
  fn test_rect_segments() {
    let x0 = 25.189500810000002;
    let x1 = 568.18950081;
    let y0 = -105.0;
    let y1 = 176.0;
    let r = Rect::from_points((x0, y0), (x1, y1));

    let path0 = r.into_path(0.0);
    assert!(
      path0
        .elements()
        .iter()
        .skip(1)
        .all(|el| !matches!(el, PathEl::MoveTo(_)))
    );

    let path1 = BezPath::from_path_segments(path0.segments());
    assert!(
      path1
        .elements()
        .iter()
        .skip(1)
        .all(|el| !matches!(el, PathEl::MoveTo(_)))
    );
  }

  #[test]
  fn test_current_position() {
    let mut path = BezPath::new();
    assert_eq!(path.current_position(), None);
    path.move_to((0., 0.));
    assert_eq!(path.current_position(), Some(Point::new(0., 0.)));
    path.line_to((10., 10.));
    assert_eq!(path.current_position(), Some(Point::new(10., 10.)));
    path.line_to((10., 0.));
    assert_eq!(path.current_position(), Some(Point::new(10., 0.)));
    path.close_path();
    assert_eq!(path.current_position(), Some(Point::new(0., 0.)));

    path.close_path();
    assert_eq!(path.current_position(), None);

    path.move_to((0., 10.));
    assert_eq!(path.current_position(), Some(Point::new(0., 10.)));
    path.close_path();
    assert_eq!(path.current_position(), Some(Point::new(0., 10.)));
    path.close_path();
    assert_eq!(path.current_position(), None);
  }

  #[test]
  fn winding_endpoints() {
    let bez = BezPath::from_vec(vec![
      PathEl::MoveTo(crate::Point::from((200.0, 410.0))),
      PathEl::CurveTo(
        crate::Point::from((139.0, 410.0)),
        crate::Point::from((90.0, 360.8772277832031)),
        crate::Point::from((90.0, 300.0)),
      ),
      PathEl::CurveTo(
        crate::Point::from((90.0, 239.0)),
        crate::Point::from((139.0, 190.0)),
        crate::Point::from((200.0, 190.0)),
      ),
      PathEl::CurveTo(
        crate::Point::from((150.0, 210.0)),
        crate::Point::from((110.0, 250.0)),
        crate::Point::from((110.0, 300.0)),
      ),
      PathEl::CurveTo(
        crate::Point::from((110.0, 349.0)),
        crate::Point::from((150.0, 390.0)),
        crate::Point::from((200.0, 390.0)),
      ),
      PathEl::ClosePath,
    ]);

    assert!(bez.contains(crate::Point::from((100.0, 300.1))));
    assert!(bez.contains(crate::Point::from((100.0, 299.9))));
    assert!(bez.contains(crate::Point::from((100.0, 300.0))));
  }

  #[test]
  fn check_close_subpaths() {
    let mut bez = BezPath::new();
    bez.move_to((10.0, 10.0));
    bez.line_to((100.0, 20.0));
    bez.line_to((60.0, 100.0));
    let elements = {
      let Ok(result) = close_subpaths(&bez);
      result
    }
    .collect::<Vec<_>>();
    bez.close_path();
    assert_eq!(&elements, bez.elements());

    let mut bez2 = BezPath::new();
    bez2.move_to((10.0, 10.0));
    bez2.line_to((100.0, 20.0));
    bez2.line_to((60.0, 100.0));
    bez2.move_to((110.0, 10.0));
    bez2.line_to((200.0, 20.0));
    bez2.line_to((160.0, 100.0));
    let elements2 = {
      let Ok(result) = close_subpaths(&bez2);
      result
    }
    .collect::<Vec<_>>();
    let mut bez3 = BezPath::new();
    bez3.move_to((10.0, 10.0));
    bez3.line_to((100.0, 20.0));
    bez3.line_to((60.0, 100.0));
    bez3.close_path();
    bez3.move_to((110.0, 10.0));
    bez3.line_to((200.0, 20.0));
    bez3.line_to((160.0, 100.0));
    bez3.close_path();
    assert_eq!(&elements2, bez3.elements());
  }

  #[test]
  fn close_subpaths_does_not_duplicate_existing_closepath() {
    let path = BezPath::from_vec(vec![
      PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
      PathEl::LineTo(crate::Point::from((10.0, 0.0))),
      PathEl::LineTo(crate::Point::from((10.0, 10.0))),
      PathEl::ClosePath,
      PathEl::MoveTo(crate::Point::from((20.0, 0.0))),
      PathEl::LineTo(crate::Point::from((30.0, 0.0))),
    ]);

    let closed = {
      let Ok(result) = close_subpaths(path.iter());
      result
    }
    .collect::<Vec<_>>();

    assert_eq!(
      closed,
      vec![
        PathEl::MoveTo(crate::Point::from((0.0, 0.0))),
        PathEl::LineTo(crate::Point::from((10.0, 0.0))),
        PathEl::LineTo(crate::Point::from((10.0, 10.0))),
        PathEl::ClosePath,
        PathEl::MoveTo(crate::Point::from((20.0, 0.0))),
        PathEl::LineTo(crate::Point::from((30.0, 0.0))),
        PathEl::ClosePath,
      ]
    );
  }
}
