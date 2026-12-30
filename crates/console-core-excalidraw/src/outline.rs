//! Polylines are shared by hit testing and painting. No pixel or toolkit types cross the boundary.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_geometry::{Containment, LineSegment, Point};
use console_core_number_conversion::whole_i32;
use console_core_state_machine::Never;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
  Rectangle,
  Diamond,
  Frame,
  Image,
  Text,
  Ellipse,
  Freedraw,
  Line,
  Arrow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Path {
  pub arrowheads: Option<[Option<crate::Arrowhead>; 2]>,
  pub decorations: [crate::Decoration; 2],
  pub pattern: crate::Stroke,
  pub points: Vec<Point<i32>>,
  pub color: String,
  pub width: u32,
  pub fill: Option<String>,
  pub file_id: Option<String>,
  pub text: Option<String>,
  pub font_size: u32,
}

pub(crate) fn rounded(at: Point<f64>) -> Result<Point<i32>, Never> {
  at.map(|coordinate| {
    let Ok(value) = whole_i32(coordinate);
    value
  })
}

impl Path {
  pub(crate) fn new(kind: Kind, ends: [Point<i32>; 2]) -> Result<Self, Never> {
    let Ok(points) = outline(kind, ends);

    let end = match kind {
      Kind::Arrow => crate::Decoration::Open(4),
      Kind::Line
      | Kind::Freedraw
      | Kind::Rectangle
      | Kind::Text
      | Kind::Ellipse
      | Kind::Diamond
      | Kind::Frame
      | Kind::Image => crate::Decoration::None,
    };
    Ok(Self {
      arrowheads: (kind == Kind::Arrow).then_some([None, Some(crate::Arrowhead::Arrow)]),
      decorations: [crate::Decoration::None, end],
      pattern: crate::Stroke::Solid,
      points,
      color: String::from("#1e1e1e"),
      width: 2,
      fill: None,
      file_id: None,
      text: (kind == Kind::Text).then(String::new),
      font_size: 20,
    })
  }

  pub(crate) fn styled(&mut self, kind: Kind, style: crate::Style) -> Result<(), Never> {
    self.width = style.width.clamp(1, 32);
    self.pattern = style.pattern;
    self.color = format!("#{:06x}", style.stroke.min(0xffffff));
    self.fill = match kind {
      Kind::Rectangle | Kind::Ellipse | Kind::Diamond => {
        style.fill.map(|rgb| format!("#{:06x}", rgb.min(0xffffff)))
      }
      Kind::Text | Kind::Image | Kind::Frame | Kind::Freedraw | Kind::Arrow | Kind::Line => None,
    };
    Ok(())
  }

  pub(crate) fn text_bounds(&mut self, at: Point<i32>) -> Result<(), Never> {
    let text = match self.text.as_deref() {
      Some(text) => text,
      None => return Ok(()),
    };
    let Ok(columns) = console_core_number_conversion::fitted::<_, i32>(
      text
        .split('\n')
        .map(|line| line.chars().count())
        .fold(0, std::cmp::max),
    );
    let Ok(rows) = console_core_number_conversion::fitted::<_, i32>(text.split('\n').count());
    let Ok(size) = console_core_number_conversion::fitted::<_, i32>(self.font_size);
    let far = Point {
      x: at.x.within_limits_add(
        columns
          .max(1)
          .within_limits_multiply(size)
          .within_limits_multiply(3)
          .within_limits_divide(5),
      ),
      y: at.y.within_limits_add(
        rows
          .within_limits_multiply(size)
          .within_limits_multiply(5)
          .within_limits_divide(4),
      ),
    };
    let Ok(points) = outline(Kind::Text, [at, far]);
    self.points = points;
    Ok(())
  }

  pub(crate) fn hits(&self, at: Point<i32>) -> Result<Containment, Never> {
    let Ok(query) = at.map(f64::from);
    let radius = f64::from(self.width) * 0.5 + 7.0;

    for [first, last] in self.points.array_windows::<2>() {
      let Ok(start) = first.map(f64::from);
      let Ok(end) = last.map(f64::from);
      let Ok(projection) = LineSegment { start, end }.nearest(query);

      match projection.distance_squared.total_cmp(&(radius * radius)) {
        std::cmp::Ordering::Less | std::cmp::Ordering::Equal => return Ok(Containment::Inside),
        std::cmp::Ordering::Greater => {}
      }
    }

    match (&self.fill, &self.text, &self.file_id) {
      (None, None, None) => return Ok(Containment::Outside),
      _ => {}
    }

    self.fill_contains(at, query)
  }

  fn fill_contains(&self, at: Point<i32>, query: Point<f64>) -> Result<Containment, Never> {
    let mut inside = Containment::Outside;

    for [first, last] in self.points.array_windows::<2>() {
      match (first.y > at.y, last.y > at.y) {
        (true, true) | (false, false) => continue,
        _ => {}
      }

      let dy = f64::from(last.y) - f64::from(first.y);
      let dx = f64::from(last.x) - f64::from(first.x);
      let crossing = f64::from(first.x) + (query.y - f64::from(first.y)) * dx / dy;
      let Ok(next) = Self::crossing(inside, crossing.partial_cmp(&query.x));
      inside = next;
    }

    Ok(inside)
  }

  fn crossing(
    inside: Containment,
    side: Option<std::cmp::Ordering>,
  ) -> Result<Containment, Never> {
    Ok(match (inside, side) {
      (place, None | Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)) => place,
      (Containment::Inside, Some(std::cmp::Ordering::Greater)) => Containment::Outside,
      (Containment::Outside, Some(std::cmp::Ordering::Greater)) => Containment::Inside,
    })
  }

  pub(crate) fn translate(&mut self, [from, to]: [Point<i32>; 2]) -> Result<(), Never> {
    for point in &mut self.points {
      point.x = point
        .x
        .within_limits_add(to.x.within_limits_subtract(from.x));
      point.y = point
        .y
        .within_limits_add(to.y.within_limits_subtract(from.y));
    }

    Ok(())
  }
}

pub(crate) fn outline(
  kind: Kind,
  [first, last]: [Point<i32>; 2],
) -> Result<Vec<Point<i32>>, Never> {
  let Ok((a, b)) = outline_kind(kind, first, last);

  match kind {
    Kind::Freedraw => Ok(vec![a]),
    Kind::Line | Kind::Arrow => {
      let mut points = vec![a, b];
      let head = (kind == Kind::Arrow).then_some(crate::Arrowhead::Arrow);
      let Ok(_) = crate::stroke::decorate(&mut points, head);
      Ok(points)
    }
    Kind::Diamond => {
      let x = a.x.midpoint(b.x);
      let y = a.y.midpoint(b.y);
      let top = Point { x, y: a.y };
      Ok(vec![
        top,
        Point { x: b.x, y },
        Point { x, y: b.y },
        Point { x: a.x, y },
        top,
      ])
    }
    Kind::Rectangle | Kind::Frame | Kind::Image | Kind::Text => Ok(vec![
      a,
      Point { x: b.x, y: a.y },
      b,
      Point { x: a.x, y: b.y },
      a,
    ]),
    Kind::Ellipse => outline_for_ellipse(a, b),
  }
}

fn outline_for_ellipse(a: Point<i32>, b: Point<i32>) -> Result<Vec<Point<i32>>, Never> {
  let rx = (f64::from(b.x) - f64::from(a.x)) * 0.5;
  let ry = (f64::from(b.y) - f64::from(a.y)) * 0.5;
  let mut points = Vec::with_capacity(65);

  for step in 0..=64 {
    let angle = f64::from(step) * std::f64::consts::TAU / 64.0;
    let Ok(at) = rounded(Point {
      x: f64::from(a.x) + rx * (1.0 + angle.cos()),
      y: f64::from(a.y) + ry * (1.0 + angle.sin()),
    });
    points.push(at);
  }

  Ok(points)
}

fn outline_kind(
  kind: Kind,
  first: Point<i32>,
  last: Point<i32>,
) -> Result<(Point<i32>, Point<i32>), Never> {
  Ok(match kind {
    Kind::Ellipse | Kind::Rectangle | Kind::Frame | Kind::Image | Kind::Text | Kind::Diamond => (
      Point {
        x: first.x.min(last.x),
        y: first.y.min(last.y),
      },
      Point {
        x: first.x.max(last.x),
        y: first.y.max(last.y),
      },
    ),
    Kind::Freedraw | Kind::Line | Kind::Arrow => (first, last),
  })
}
