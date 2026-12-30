//! Adapt Kurbo path elements to the shared contour machine.
use crate::{CubicBez, Line, PathEl, PathSeg, Point, QuadBez};
use console_core_curve_geometry::traversal::{Command, Segment};

pub(crate) type Cursor = console_core_curve_geometry::traversal::Cursor<Point>;

impl From<PathEl> for Command<Point> {
  fn from(element: PathEl) -> Self {
    match element {
      PathEl::MoveTo(p) => Self::MoveTo(p),
      PathEl::LineTo(p) => Self::LineTo(p),
      PathEl::QuadTo(a, p) => Self::QuadTo(a, p),
      PathEl::CurveTo(a, b, p) => Self::CurveTo(a, b, p),
      PathEl::ClosePath => Self::ClosePath,
    }
  }
}

impl From<Segment<Point>> for PathSeg {
  fn from(segment: Segment<Point>) -> Self {
    match segment {
      Segment::Line([a, b]) => Self::Line(Line::new(a, b)),
      Segment::Quad([a, b, c]) => Self::Quad(QuadBez::new(a, b, c)),
      Segment::Cubic([a, b, c, d]) => Self::Cubic(CubicBez::new(a, b, c, d)),
    }
  }
}
