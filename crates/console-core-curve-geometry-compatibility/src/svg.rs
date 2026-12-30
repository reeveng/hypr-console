//! SVG path representation.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering::{Equal, Greater, Less};
use core::error::Error;
use core::f64::consts::PI;
use core::fmt::{self, Display, Formatter};
#[cfg(feature = "std")]
use std::io::{self, Write};

use crate::{Arc, BezPath, ParamCurve, PathEl, PathSeg, Point, Vec2};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "SvgArc preserves its signature because the two SVG arc flags are independent and all four combinations select distinct arcs"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply SvgArc coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SvgArc {
  pub from: Point,
  pub to: Point,
  pub radii: Vec2,
  pub x_rotation: f64,
  pub large_arc: bool,
  pub sweep: bool,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "BezPath preserves its signature because Kurbo clients use its return values directly"
  )
)]
impl BezPath {
  #[must_use]
  pub fn from_path_segments(segments: impl Iterator<Item = PathSeg>) -> BezPath {
    let mut path_elements = Vec::new();
    let mut current_pos = None;

    for segment in segments {
      let start = segment.start();

      match crate::decision::Equality::from(Some(start) == current_pos) {
        crate::decision::Equality::Unequal => {
          path_elements.push(PathEl::MoveTo(start));
        }
        crate::decision::Equality::Equal => {}
      }

      path_elements.push(segment.as_path_el());
      current_pos = Some(segment.end());
    }

    BezPath::from_vec(path_elements)
  }

  #[must_use]
  pub fn to_svg(&self) -> String {
    SvgPath(self).to_string()
  }

  #[cfg(feature = "std")]
  pub fn write_to<W: Write>(&self, mut writer: W) -> io::Result<()> {
    write!(writer, "{}", SvgPath(self))
  }

  pub fn from_svg(data: &str) -> Result<BezPath, SvgParseError> {
    let mut parser = Parser {
      input: Tokens(data),
      contour: Contour::Empty,
      current: Point::ORIGIN,
      control: Control::None,
      repeat: None,
    };
    let mut path = BezPath::new();

    for _ in data.bytes() {
      let command = parser.input.command(parser.repeat)?;

      match command {
        Some(letter) => parser.apply(letter, &mut path)?,
        None => return Ok(path),
      }
    }

    Ok(path)
  }
}

struct SvgPath<'a>(&'a BezPath);

fn write_element(element: PathEl, writer: &mut Formatter<'_>) -> fmt::Result {
  match element {
    PathEl::MoveTo(p) => write!(writer, "M{},{}", p.x, p.y),
    PathEl::LineTo(p) => write!(writer, "L{},{}", p.x, p.y),
    PathEl::QuadTo(p1, p2) => write!(writer, "Q{},{} {},{}", p1.x, p1.y, p2.x, p2.y),
    PathEl::CurveTo(p1, p2, p3) => write!(
      writer,
      "C{},{} {},{} {},{}",
      p1.x, p1.y, p2.x, p2.y, p3.x, p3.y
    ),
    PathEl::ClosePath => write!(writer, "Z"),
  }
}

impl Display for SvgPath<'_> {
  fn fmt(&self, writer: &mut Formatter<'_>) -> fmt::Result {
    let mut separator = "";

    for el in self.0.elements() {
      writer.write_str(separator)?;
      separator = " ";

      write_element(*el, writer)?;
    }

    Ok(())
  }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum SvgParseError {
  Wrong,
  UnexpectedEof,
  UnknownCommand(char),
  UninitializedPath,
}

impl Display for SvgParseError {
  fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
    match self {
      SvgParseError::Wrong => write!(f, "Unable to parse a number"),
      SvgParseError::UnexpectedEof => write!(f, "Unexpected EOF"),
      SvgParseError::UnknownCommand(letter) => write!(f, "Unknown command, \"{letter}\""),
      SvgParseError::UninitializedPath => {
        write!(f, "Uninitialized path (missing moveto command)")
      }
    }
  }
}

impl Error for SvgParseError {}

use console_core_never::Never;

struct Tokens<'a>(&'a str);

struct ArcHeader<T> {
  radii: Point,
  rotation: T,
  large: Flag,
  sweep: Flag,
}

enum Flag {
  Set,
  Clear,
}

impl<'a> Tokens<'a> {
  fn whitespace(&mut self) -> Result<(), Never> {
    self.0 = self.0.trim_start_matches([' ', '\t', '\r', '\n', '\x0c']);
    Ok(())
  }

  fn separator(&mut self) -> Result<(), Never> {
    let Ok(()) = self.whitespace();

    match self.0.strip_prefix(',') {
      Some(rest) => self.0 = rest,
      None => {}
    }

    Ok(())
  }

  fn command(&mut self, repeat: Option<char>) -> Result<Option<char>, SvgParseError> {
    let Ok(()) = self.whitespace();
    let mut chars = self.0.chars();

    match chars.next() {
      Some(letter @ ('A'..='Z' | 'a'..='z')) => {
        self.0 = chars.as_str();
        Ok(Some(letter))
      }
      Some('+' | '-' | '.' | '0'..='9') => repeat.map(Some).ok_or(SvgParseError::Wrong),
      Some(other) => Err(SvgParseError::UnknownCommand(other)),
      None => Ok(None),
    }
  }

  fn signed_digits(text: &str) -> Result<&str, Never> {
    let unsigned = match text.strip_prefix(['+', '-']) {
      Some(rest) => rest,
      None => text,
    };

    Ok(unsigned.trim_start_matches(|c: char| c.is_ascii_digit()))
  }

  fn after_number(&self) -> Result<&'a str, Never> {
    let Ok(integer) = Self::signed_digits(self.0);
    let fraction = match integer.strip_prefix('.') {
      Some(rest) => rest.trim_start_matches(|c: char| c.is_ascii_digit()),
      None => integer,
    };
    let suffix = match fraction.strip_prefix(['e', 'E']) {
      Some(rest) => {
        let Ok(digits) = Self::signed_digits(rest);
        digits
      }
      None => fraction,
    };

    Ok(suffix)
  }

  fn number(&mut self) -> Result<f64, SvgParseError> {
    let Ok(()) = self.whitespace();
    let Ok(suffix) = self.after_number();
    let prefix = self
      .0
      .get(..self.0.len().wrapping_sub(suffix.len()))
      .ok_or(SvgParseError::Wrong)?;
    let value =
      console_core_finite_numbers::parse_f64(prefix).map_err(|_| SvgParseError::Wrong)?;
    self.0 = suffix;
    let Ok(()) = self.separator();
    Ok(value)
  }

  fn pair(&mut self) -> Result<Point, SvgParseError> {
    let x = self.number()?;
    let y = self.number()?;
    Ok(Point::new(x, y))
  }

  fn arc_header(&mut self) -> Result<ArcHeader<f64>, SvgParseError> {
    let radii = self.pair()?;
    let rotation = self.number()?;
    let large = self.flag()?;
    let sweep = self.flag()?;
    Ok(ArcHeader {
      radii,
      rotation,
      large,
      sweep,
    })
  }

  fn flag(&mut self) -> Result<Flag, SvgParseError> {
    let Ok(()) = self.whitespace();
    let mut chars = self.0.chars();
    let flag = match chars.next() {
      Some('0') => Flag::Clear,
      Some('1') => Flag::Set,
      Some(_) => return Err(SvgParseError::Wrong),
      None => return Err(SvgParseError::UnexpectedEof),
    };
    self.0 = chars.as_str();
    let Ok(()) = self.separator();
    Ok(flag)
  }
}

enum Contour {
  Empty,
  Open(Point),
  Closed(Point),
}

enum Control {
  None,
  Quadratic(Point),
  Cubic(Point),
}

struct Parser<'a> {
  input: Tokens<'a>,
  contour: Contour,
  current: Point,
  control: Control,
  repeat: Option<char>,
}

impl Parser<'_> {
  fn point(&mut self, letter: char) -> Result<Point, SvgParseError> {
    let pair = self.input.pair()?;
    Ok(match letter {
      'a'..='z' => self.current + pair.to_vec2(),
      _ => pair,
    })
  }

  fn apply(&mut self, letter: char, path: &mut BezPath) -> Result<(), SvgParseError> {
    match letter {
      'm' => self.begin([letter, 'l'], path),
      'M' => self.begin([letter, 'L'], path),
      'z' | 'Z' => self.close(path),
      _ => self.draw(letter, path),
    }
  }

  fn begin(
    &mut self,
    [letter, following]: [char; 2],
    path: &mut BezPath,
  ) -> Result<(), SvgParseError> {
    let point = self.point(letter)?;
    path.move_to(point);
    self.current = point;
    self.contour = Contour::Open(point);
    self.control = Control::None;
    self.repeat = Some(following);
    Ok(())
  }

  fn close(&mut self, path: &mut BezPath) -> Result<(), SvgParseError> {
    let start = match self.contour {
      Contour::Empty => return Err(SvgParseError::UninitializedPath),
      Contour::Open(start) | Contour::Closed(start) => start,
    };
    path.close_path();
    self.current = start;
    self.contour = Contour::Closed(start);
    self.control = Control::None;
    self.repeat = None;
    Ok(())
  }

  fn draw(&mut self, letter: char, path: &mut BezPath) -> Result<(), SvgParseError> {
    match self.contour {
      Contour::Empty => return Err(SvgParseError::UninitializedPath),
      Contour::Open(_) => {}
      Contour::Closed(start) => {
        path.move_to(start);
        self.contour = Contour::Open(start);
      }
    }

    self.repeat = Some(letter);
    self.append(letter, path)
  }

  fn append(&mut self, letter: char, path: &mut BezPath) -> Result<(), SvgParseError> {
    let element = match letter {
      'a' | 'A' => return self.arc(letter, path),
      'c' | 'C' | 's' | 'S' | 't' | 'T' | 'q' | 'Q' => self.curve(letter)?,
      _ => self.line(letter)?,
    };
    path.push(element);
    Ok(())
  }

  fn line(&mut self, letter: char) -> Result<PathEl, SvgParseError> {
    let point = match letter {
      'l' | 'L' => self.point(letter)?,
      'h' | 'H' | 'v' | 'V' => self.axis_point(letter)?,
      _ => return Err(SvgParseError::UnknownCommand(letter)),
    };

    self.current = point;
    self.control = Control::None;
    Ok(PathEl::LineTo(point))
  }

  fn axis_point(&mut self, letter: char) -> Result<Point, SvgParseError> {
    let value = self.input.number()?;
    let mut point = self.current;

    match letter {
      'h' => point.x += value,
      'H' => point.x = value,
      'v' => point.y += value,
      _ => point.y = value,
    }

    Ok(point)
  }

  fn first_control(&mut self, letter: char) -> Result<Point, SvgParseError> {
    match (letter, &self.control) {
      ('s' | 'S', Control::Cubic(p)) | ('t' | 'T', Control::Quadratic(p)) => {
        let Ok(reflected) = p.reflected_across(*self.current);
        Ok(Point::from(reflected))
      }
      ('s' | 'S' | 't' | 'T', _) => Ok(self.current),
      _ => self.point(letter),
    }
  }

  fn curve(&mut self, letter: char) -> Result<PathEl, SvgParseError> {
    let first = self.first_control(letter)?;
    let second = self.point(letter)?;

    match letter {
      'q' | 'Q' | 't' | 'T' => {
        self.control = Control::Quadratic(first);
        self.current = second;
        Ok(PathEl::QuadTo(first, second))
      }
      _ => {
        let end = self.point(letter)?;
        self.control = Control::Cubic(second);
        self.current = end;
        Ok(PathEl::CurveTo(first, second, end))
      }
    }
  }

  fn arc(&mut self, letter: char, path: &mut BezPath) -> Result<(), SvgParseError> {
    let ArcHeader {
      radii,
      rotation,
      large,
      sweep,
    } = self.input.arc_header()?;
    let to = self.point(letter)?;
    let definition = SvgArc {
      from: self.current,
      to,
      radii: radii.to_vec2(),
      x_rotation: rotation.to_radians(),
      large_arc: matches!(large, Flag::Set),
      sweep: matches!(sweep, Flag::Set),
    };

    match Arc::from_svg_arc(&definition) {
      Some(arc) => path.extend(arc.append_iter(0.1)),
      None => path.line_to(to),
    }

    self.current = to;
    self.control = Control::None;
    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "SvgArc preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "SvgArc preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
impl SvgArc {
  fn sweep_from(&self, [start, end]: [f64; 2]) -> Result<f64, Never> {
    let angle = (end - start) % (2.0 * PI);

    Ok(match (self.sweep, angle.partial_cmp(&0.0)) {
      (true, Some(Less)) => angle + 2.0 * PI,
      (false, Some(Greater)) => angle - 2.0 * PI,
      _ => angle,
    })
  }

  fn scaled_radii(&self, p: Vec2) -> Result<Vec2, Never> {
    let mut rx = self.radii.x.abs();
    let mut ry = self.radii.y.abs();
    let rf = p.x * p.x / (rx * rx) + p.y * p.y / (ry * ry);

    match rf.partial_cmp(&1.0) {
      Some(Greater) => {
        let scale = rf.sqrt();
        rx *= scale;
        ry *= scale;
      }
      Some(Less | Equal) | None => {}
    }

    Ok(Vec2::new(rx, ry))
  }

  #[must_use]
  fn center_offset(&self, p: Vec2) -> Option<(Vec2, Vec2)> {
    let Ok(radii) = self.scaled_radii(p);
    let Vec2 { x: rx, y: ry } = radii;
    let rxry = rx * ry;
    let rxpy = rx * p.y;
    let rypx = ry * p.x;
    let sum_of_sq = rxpy * rxpy + rypx * rypx;

    match sum_of_sq.classify() {
      core::num::FpCategory::Zero => return None,
      core::num::FpCategory::Normal | core::num::FpCategory::Subnormal => {}
      core::num::FpCategory::Nan | core::num::FpCategory::Infinite => return None,
    }

    let sign_coe = match crate::decision::Equality::from(self.large_arc == self.sweep) {
      crate::decision::Equality::Equal => -1.0,
      crate::decision::Equality::Unequal => 1.0,
    };
    let coe = sign_coe * ((rxry * rxry - sum_of_sq) / sum_of_sq).abs().sqrt();
    let transformed_cx = coe * rxpy / ry;
    let transformed_cy = -coe * rypx / rx;

    Some((radii, Vec2::new(transformed_cx, transformed_cy)))
  }

  #[must_use]
  pub fn is_straight_line(&self) -> bool {
    match crate::decision::CriterionMet::from(match (self.radii.x.abs()).partial_cmp(&(1e-5)) {
      Some(Less | Equal) => true,
      Some(Greater) | None => self.radii.y.abs() <= 1e-5,
    }) {
      crate::decision::CriterionMet::Satisfied => true,
      crate::decision::CriterionMet::Unsatisfied => self.from == self.to,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Arc preserves its signature because Kurbo clients use its return values directly"
  )
)]
impl Arc {
  #[must_use]
  pub fn from_svg_arc(arc: &SvgArc) -> Option<Arc> {
    match crate::decision::CriterionMet::from(arc.is_straight_line()) {
      crate::decision::CriterionMet::Satisfied => {
        return None;
      }
      crate::decision::CriterionMet::Unsatisfied => {}
    }

    let xr = arc.x_rotation % (2.0 * PI);
    let (sin_phi, cos_phi) = xr.sin_cos();
    let hd_x = (arc.from.x - arc.to.x) * 0.5;
    let hd_y = (arc.from.y - arc.to.y) * 0.5;
    let midpoint = arc.from.midpoint(arc.to);

    let p = Vec2::new(
      cos_phi * hd_x + sin_phi * hd_y,
      -sin_phi * hd_x + cos_phi * hd_y,
    );

    let (radii, offset) = arc.center_offset(p)?;
    let Vec2 { x: rx, y: ry } = radii;
    let Vec2 {
      x: transformed_cx,
      y: transformed_cy,
    } = offset;
    let center = Point::new(
      cos_phi * transformed_cx - sin_phi * transformed_cy + midpoint.x,
      sin_phi * transformed_cx + cos_phi * transformed_cy + midpoint.y,
    );

    let start_v = Vec2::new((p.x - transformed_cx) / rx, (p.y - transformed_cy) / ry);
    let end_v = Vec2::new((-p.x - transformed_cx) / rx, (-p.y - transformed_cy) / ry);

    let start_angle = start_v.atan2();

    let Ok(sweep_angle) = arc.sweep_from([start_angle, end_v.atan2()]);

    Some(Arc {
      center,
      radii: Vec2::new(rx, ry),
      start_angle,
      sweep_angle,
      x_rotation: arc.x_rotation,
    })
  }
}

#[cfg(test)]
mod tests {
  use crate::{BezPath, CubicBez, Line, ParamCurve, PathEl, PathSeg, Point, QuadBez, Shape};
  use alloc::vec::Vec;

  #[test]
  fn malformed_exponents_and_numbers_after_close_are_rejected() {
    for data in [
      "M1e,2",
      "M1e400,2",
      "M+ 2",
      "M0,0z1",
      "M0,0L3,",
      "M0,0A1 1 0 2 0 1 1",
    ] {
      assert!(matches!(
        BezPath::from_svg(data),
        Err(super::SvgParseError::Wrong)
      ));
    }
  }

  #[test]
  fn smooth_curves_reflect_only_matching_controls() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M0,0 Q1,2 2,1 S4,5 6,7 T9,9")?;
    assert_eq!(path.to_svg(), "M0,0 Q1,2 2,1 C2,1 4,5 6,7 Q6,7 9,9");
    Ok(())
  }

  #[test]
  fn test_parse_svg() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("m10 10 100 0 0 100 -100 0z")?;
    assert_eq!(path.segments().count(), 4);
    Ok(())
  }

  #[test]
  fn test_parse_svg2() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M3.5 8a.5.5 0 01.5-.5h8a.5.5 0 010 1H4a.5.5 0 01-.5-.5z")?;
    assert_eq!(path.segments().count(), 6);
    Ok(())
  }

  #[test]
  fn test_parse_svg_arc() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M 100 100 A 25 25 0 1 0 -25 25 z")?;
    assert_eq!(path.segments().count(), 3);
    Ok(())
  }

  #[test]
  fn test_parse_svg_arc_pie() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M 100 100 h 25 a 25 25 0 1 0 -25 25 z")?;

    assert_eq!(path.area().round(), -1473.0);
    assert_eq!(path.perimeter(1e-6).round(), 168.0);
    Ok(())
  }

  #[test]
  fn test_parse_svg_uninitialized() {
    let path = BezPath::from_svg("L10 10 100 0 0 100");
    assert!(matches!(path, Err(super::SvgParseError::UninitializedPath)));
  }

  #[test]
  fn test_parse_scientific_notation() -> Result<(), crate::SvgParseError> {
    let path = BezPath::from_svg("M 0 0 L 1e-123 -4E+5")?;
    assert_eq!(
      path.elements(),
      &[
        PathEl::MoveTo(Point::new(0.0, 0.0)),
        PathEl::LineTo(Point::new(1e-123, -4E+5))
      ]
    );
    Ok(())
  }

  #[test]
  fn test_write_svg_single() {
    let segments = [crate::PathSeg::from(CubicBez::new(
      Point::new(10., 10.),
      Point::new(20., 20.),
      Point::new(30., 30.),
      Point::new(40., 40.),
    ))];
    let path = BezPath::from_path_segments(segments.iter().cloned());

    assert_eq!(path.to_svg(), "M10,10 C20,20 30,30 40,40");
  }

  #[test]
  fn test_write_svg_two_nomove() {
    let segments = [
      crate::PathSeg::from(CubicBez::new(
        Point::new(10., 10.),
        Point::new(20., 20.),
        Point::new(30., 30.),
        Point::new(40., 40.),
      )),
      crate::PathSeg::from(CubicBez::new(
        Point::new(40., 40.),
        Point::new(30., 30.),
        Point::new(20., 20.),
        Point::new(10., 10.),
      )),
    ];
    let path = BezPath::from_path_segments(segments.iter().cloned());

    assert_eq!(
      path.to_svg(),
      "M10,10 C20,20 30,30 40,40 C30,30 20,20 10,10"
    );
  }

  #[test]
  fn test_write_svg_two_move() {
    let segments = [
      crate::PathSeg::from(CubicBez::new(
        Point::new(10., 10.),
        Point::new(20., 20.),
        Point::new(30., 30.),
        Point::new(40., 40.),
      )),
      crate::PathSeg::from(CubicBez::new(
        Point::new(50., 50.),
        Point::new(30., 30.),
        Point::new(20., 20.),
        Point::new(10., 10.),
      )),
    ];
    let path = BezPath::from_path_segments(segments.iter().cloned());

    assert_eq!(
      path.to_svg(),
      "M10,10 C20,20 30,30 40,40 M50,50 C30,30 20,20 10,10"
    );
  }

  fn next_segment(
    samples: &mut crate::samples::Samples,
    [case, index]: [u32; 2],
    start: Point,
  ) -> Result<PathSeg, console_core_never::Never> {
    let Ok(points) = samples.points();
    let [a, b, c, d] = points.map(Point::from);
    let first = match index.wrapping_rem(2) {
      0 => a,
      _ => start,
    };
    let segment: PathSeg = match index.wrapping_add(case).wrapping_rem(3) {
      0 => crate::PathSeg::from(Line::new(first, b)),
      1 => crate::PathSeg::from(QuadBez::new(first, b, c)),
      _ => crate::PathSeg::from(CubicBez::new(first, b, c, d)),
    };
    Ok(segment)
  }

  #[test]
  fn test_serialize_deserialize() -> Result<(), super::SvgParseError> {
    let mut samples = crate::samples::Samples::default();

    for case in 0u32..100 {
      let mut start = Point::ORIGIN;
      let mut segments = Vec::new();

      for index in 0..case.wrapping_rem(10) {
        let Ok(segment) = next_segment(&mut samples, [case, index], start);
        start = segment.end();
        segments.push(segment);
      }

      let svg = BezPath::from_path_segments(segments.iter().copied()).to_svg();
      let decoded = BezPath::from_svg(&svg)?;
      assert!(decoded.segments().eq(segments));
    }

    Ok(())
  }
}
