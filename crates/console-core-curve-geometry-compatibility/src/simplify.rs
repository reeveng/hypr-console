//! Simplification of a Bézier path.
//!
//! This module is currently experimental.
//!
//! The methods in this module create a `SimplifyBezPath` object, which can then
//! be fed to [`fit_to_bezpath`] or [`fit_to_bezpath_opt`] depending on the degree
//! of optimization desired.
//!
//! The implementation uses a number of techniques to achieve high performance and
//! accuracy. The parameter (generally written `t`) evenly divides the curve segments
//! in the original, so sampling can be done in constant time. The derivatives are
//! computed analytically, as that is straightforward with Béziers.
//!
//! The areas and moments are computed analytically (using Green's theorem), and
//! the prefix sum is stored. Thus, it is possible to analytically compute the area
//! and moment of any subdivision of the curve, also in constant time, by taking
//! the difference of two stored prefix sum values, then fixing up the subsegments.
//!
//! A current limitation (hoped to be addressed in the future) is that non-regular
//! cubic segments may have tangents computed incorrectly. This can easily happen,
//! for example when setting a control point equal to an endpoint.
//!
//! In addition, this method does not report corners (adjoining segments where the
//! tangents are not continuous). It is not clear whether it's best to handle such
//! cases here, or in client code.
//!
//! [`fit_to_bezpath`]: crate::fit_to_bezpath
//! [`fit_to_bezpath_opt`]: crate::fit_to_bezpath_opt
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::bezpath::traversal::Cursor;
use alloc::vec::Vec;
use console_core_curve_geometry::{bezier::Parameter, integration::Accuracy, traversal::Command};
use console_core_state_machine::{Never, SingleEffectMachine};
use core::cmp::Ordering::{Equal, Greater, Less};

use core::ops::Range;

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

use crate::{
  BezPath, CubicBez, CurveFitSample, ParamCurve, ParamCurveDeriv, ParamCurveFit, PathEl, PathSeg,
  Point, Vec2, fit_to_bezpath, fit_to_bezpath_opt,
};

pub struct SimplifyBezPath(Vec<SimplifyCubic>);

struct SimplifyCubic {
  c: CubicBez,

  moments: (f64, f64, f64),
}

struct AngleThreshold<T>(T);

pub struct SimplifyOptions {
  angle_thresh: AngleThreshold<f64>,
  opt_level: SimplifyOptLevel,
}

pub enum SimplifyOptLevel {
  Subdivide,
  Optimize,
}

impl Default for SimplifyOptions {
  fn default() -> Self {
    let opt_level = SimplifyOptLevel::Subdivide;
    SimplifyOptions {
      angle_thresh: AngleThreshold(1e-3),
      opt_level,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "moment_integrals preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[doc(hidden)]
#[must_use]
pub fn moment_integrals(c: CubicBez) -> (f64, f64, f64) {
  let (x0, y0) = (c.p0.x, c.p0.y);
  let (x1, y1) = (c.p1.x - x0, c.p1.y - y0);
  let (x2, y2) = (c.p2.x - x0, c.p2.y - y0);
  let (x3, y3) = (c.p3.x - x0, c.p3.y - y0);

  let r0 = 3. * x1;
  let r1 = 3. * y1;
  let r2 = x2 * y3;
  let r3 = x3 * y2;
  let r4 = x3 * y3;
  let r5 = 27. * y1;
  let r6 = x1 * x2;
  let r7 = 27. * y2;
  let r8 = 45. * r2;
  let r9 = 18. * x3;
  let r10 = x1 * y1;
  let r11 = 30. * x1;
  let r12 = 45. * x3;
  let r13 = x2 * y1;
  let r14 = 45. * r3;
  let r15 = x1.powi(2);
  let r16 = 18. * y3;
  let r17 = x2.powi(2);
  let r18 = 45. * y3;
  let r19 = x3.powi(2);
  let r20 = 30. * y1;
  let r21 = y2.powi(2);
  let r22 = y3.powi(2);
  let r23 = y1.powi(2);
  let a = -r0 * y2 - r0 * y3 + r1 * x2 + r1 * x3 - 6. * r2 + 6. * r3 + 10. * r4;

  let lift = x3 * y0;
  let area = a * 0.05 + lift;
  let x = r10 * r9 - r11 * r4 + r12 * r13 + r14 * x2 - r15 * r16 - r15 * r7 - r17 * r18
    + r17 * r5
    + r19 * r20
    + 105. * r19 * y2
    + 280. * r19 * y3
    - 105. * r2 * x3
    + r5 * r6
    - r6 * r7
    - r8 * x1;
  let y = -r10 * r16 - r10 * r7 - r11 * r22 + r12 * r21 + r13 * r7 + r14 * y1 - r18 * x1 * y2
    + r20 * r4
    - 27. * r21 * x1
    - 105. * r22 * x2
    + 140. * r22 * x3
    + r23 * r9
    + 27. * r23 * x2
    + 105. * r3 * y3
    - r8 * y2;

  let mx = x * (1. / 840.) + x0 * area + 0.5 * x3 * lift;
  let my = y * (1. / 420.) + y0 * a * 0.1 + y0 * lift;

  (area, mx, my)
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "SimplifyBezPath preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply SimplifyBezPath coordinates and curve parameters as f64"
  )
)]
impl SimplifyBezPath {
  #[must_use]
  pub fn new(path: impl IntoIterator<Item = PathEl>) -> Self {
    let mut curves = Vec::new();
    let (mut a, mut x, mut y) = (0.0, 0.0, 0.0);

    for segment in crate::segments(path) {
      let c = segment.to_cubic();
      let (area, mx, my) = moment_integrals(c);
      a += area;
      x += mx;
      y += my;
      curves.push(SimplifyCubic {
        c,
        moments: (a, x, y),
      });
    }

    Self(curves)
  }

  fn scale(&self, Parameter(t): Parameter<f64>) -> Result<(u32, f64), Never> {
    let Ok(count) = console_core_number_conversion::fitted::<_, u32>(self.0.len());
    let scaled = t * f64::from(count);
    let Ok(index) = console_core_number_conversion::toward_zero_u32(scaled.floor());
    Ok((index, scaled - scaled.floor()))
  }

  fn at(&self, index: u32) -> Result<Option<&SimplifyCubic>, Never> {
    let Ok(position) = console_core_number_conversion::index(index);
    Ok(self.0.get(position))
  }

  fn piece(&self, index: u32, range: Range<f64>) -> Result<(f64, f64, f64), Never> {
    let Ok(segment) = self.at(index);

    Ok(match (segment, range.start.partial_cmp(&range.end)) {
      (Some(part), Some(Less | Greater)) => moment_integrals(part.c.subsegment(range)),
      _ => (0., 0., 0.),
    })
  }
}

impl ParamCurveFit for SimplifyBezPath {
  fn sample_pt_deriv(&self, t: f64) -> (Point, Vec2) {
    let Ok(count) = console_core_number_conversion::fitted::<_, u32>(self.0.len());
    let sample = self.sample_pt_tangent(t, 1.0);
    (sample.p, sample.tangent * f64::from(count))
  }

  fn sample_pt_tangent(&self, t: f64, _: f64) -> CurveFitSample {
    let Ok((index, fraction)) = self.scale(Parameter(t));
    let Ok(segment) = self.at(index);
    let (curve, position) = match (segment, self.0.last()) {
      (Some(part), _) => (part.c, fraction),
      (None, Some(last)) => (last.c, 1.0),
      (None, None) => {
        return CurveFitSample {
          p: Point::ORIGIN,
          tangent: Vec2::ZERO,
        };
      }
    };
    CurveFitSample {
      p: curve.eval(position),
      tangent: curve.deriv().eval(position).to_vec2(),
    }
  }

  fn moment_integrals(&self, range: Range<f64>) -> (f64, f64, f64) {
    let Ok((i0, t0)) = self.scale(Parameter(range.start));
    let Ok((i1, t1)) = self.scale(Parameter(range.end));

    match i0.cmp(&i1) {
      Equal => {
        let Ok(value) = self.piece(i0, t0..t1);
        return value;
      }
      Less | Greater => {}
    }

    let Ok((a0, x0, y0)) = self.piece(i0, t0..1.0);
    let Ok((a1, x1, y1)) = self.piece(i1, 0.0..t1);
    let ends = (a0 + a1, x0 + x1, y0 + y1);
    let Ok(left) = self.at(i0);
    let Ok(right) = self.at(i1.wrapping_sub(1));

    match (i1.cmp(&i0.wrapping_add(1)), left, right) {
      (Greater, Some(first), Some(last)) => {
        let (a2, x2, y2) = first.moments;
        let (a3, x3, y3) = last.moments;
        (ends.0 + (a3 - a2), ends.1 + (x3 - x2), ends.2 + (y3 - y2))
      }
      _ => ends,
    }
  }

  fn break_cusp(&self, _: Range<f64>) -> Option<f64> {
    None
  }
}

#[derive(Default)]
enum Connection {
  #[default]
  Move,
  Join,
}

impl Connection {
  fn append(&self, result: &mut BezPath, path: &BezPath) -> Result<(), Never> {
    match self {
      Self::Move => result.extend(path.iter()),
      Self::Join => result.extend(path.iter().skip(1)),
    }

    Ok(())
  }
}

#[derive(Default)]
struct SimplifyState {
  queue: BezPath,
  result: BezPath,
  connection: Connection,
  previous: Option<PathSeg>,
}

impl SimplifyState {
  fn draw(
    &mut self,
    segment: PathSeg,
    accuracy: Accuracy<f64>,
    options: &SimplifyOptions,
  ) -> Result<(), Never> {
    let start = segment.start();
    let stationary = match segment {
      PathSeg::Line(line) => start == line.p1,
      PathSeg::Quad(q) => matches!((start == q.p1, start == q.p2), (true, true)),
      PathSeg::Cubic(c) => matches!(
        (start == c.p1, start == c.p2, start == c.p3),
        (true, true, true)
      ),
    };

    match crate::decision::Equality::from(stationary) {
      crate::decision::Equality::Equal => return Ok(()),
      crate::decision::Equality::Unequal => {}
    }

    let Ok(()) = self.join(segment, accuracy, options);
    self.queue.push(segment.as_path_el());
    self.previous = Some(segment);
    Ok(())
  }

  fn join(
    &mut self,
    segment: PathSeg,
    accuracy: Accuracy<f64>,
    options: &SimplifyOptions,
  ) -> Result<(), Never> {
    match self.previous {
      Some(last) => {
        let Ok((_, before)) = last.tangents();
        let Ok((after, _)) = segment.tangents();
        let threshold = before.dot(after).abs() * options.angle_thresh.0;

        match before.cross(after).abs().partial_cmp(&threshold) {
          Some(Greater) => {
            let Ok(()) = self.flush(accuracy, options);
          }
          Some(Less | Equal) | None => {}
        }
      }
      None => {}
    }

    self.begin(segment.start())
  }

  fn begin(&mut self, start: Point) -> Result<(), Never> {
    match self.queue.elements() {
      [] => self.queue.move_to(start),
      [_, ..] => {}
    }

    Ok(())
  }

  fn flush(
    &mut self,
    Accuracy(accuracy): Accuracy<f64>,
    options: &SimplifyOptions,
  ) -> Result<(), Never> {
    let path;
    let source = match self.queue.elements() {
      [] | [_] => return Ok(()),
      [_, _] => &self.queue,
      _ => {
        let curve = SimplifyBezPath::new(&self.queue);
        path = match options.opt_level {
          SimplifyOptLevel::Subdivide => fit_to_bezpath(&curve, accuracy),
          SimplifyOptLevel::Optimize => fit_to_bezpath_opt(&curve, accuracy),
        };
        &path
      }
    };
    let Ok(()) = self.connection.append(&mut self.result, source);

    self.connection = Connection::Join;
    self.queue.truncate(0);
    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "simplify_bezpath preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply simplify_bezpath coordinates and curve parameters as f64"
  )
)]
#[must_use]
pub fn simplify_bezpath(
  path: impl IntoIterator<Item = PathEl>,
  accuracy: f64,
  options: &SimplifyOptions,
) -> BezPath {
  let mut cursor = Cursor::Empty;
  let mut state = SimplifyState::default();
  let tolerance = Accuracy(accuracy);

  for element in path {
    let Ok(effect) = cursor.observe(Command::from(element));

    match (element, effect) {
      (PathEl::MoveTo(_), _) => {
        let Ok(()) = state.flush(tolerance, options);
        state.connection = Connection::Move;
        state.previous = None;
      }
      (PathEl::ClosePath, _) => {
        let Ok(()) = state.flush(tolerance, options);
        state.result.close_path();
        state.connection = Connection::Move;
        state.previous = None;
      }
      (_, Some(segment)) => {
        let Ok(()) = state.draw(PathSeg::from(segment), tolerance, options);
      }
      (_, None) => {}
    }
  }

  let Ok(()) = state.flush(tolerance, options);
  state.result
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "SimplifyOptions preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply SimplifyOptions coordinates and curve parameters as f64"
  )
)]
impl SimplifyOptions {
  #[must_use]
  pub fn opt_level(mut self, level: SimplifyOptLevel) -> Self {
    self.opt_level = level;
    self
  }

  #[must_use]
  pub fn angle_thresh(mut self, thresh: f64) -> Self {
    self.angle_thresh = AngleThreshold(thresh);
    self
  }
}

#[cfg(test)]
mod tests {
  use crate::BezPath;

  use super::{SimplifyOptions, simplify_bezpath};

  #[test]
  fn simplify_lines_corner() {
    let mut path = BezPath::new();
    path.move_to((1., 2.));
    path.line_to((3., 4.));
    path.line_to((10., 5.));
    let options = SimplifyOptions::default();
    let simplified = simplify_bezpath(path.clone(), 1.0, &options);
    assert_eq!(path, simplified);
  }
}
