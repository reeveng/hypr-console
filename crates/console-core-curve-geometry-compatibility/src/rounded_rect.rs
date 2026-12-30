//! A rectangle with rounded corners.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::f64::consts::{FRAC_PI_2, FRAC_PI_4};
use core::ops::{Add, Sub};

use crate::{Arc, PathEl, Point, Rect, RoundedRectRadii, Shape, Size, Vec2, arc::ArcAppendIter};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RoundedRect {
  rect: Rect,
  radii: RoundedRectRadii,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "RoundedRect preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "RoundedRect preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call RoundedRect with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply RoundedRect coordinates and curve parameters as f64"
  )
)]
impl RoundedRect {
  #[inline]
  #[must_use]
  pub fn new(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    radii: impl Into<RoundedRectRadii>,
  ) -> RoundedRect {
    RoundedRect::from_rect(Rect::new(x0, y0, x1, y1), radii)
  }

  #[inline]
  #[must_use]
  pub fn from_rect(rect: Rect, radii: impl Into<RoundedRectRadii>) -> RoundedRect {
    let rect_2 = rect.abs();
    let shortest_side_length = (rect_2.width()).min(rect_2.height());
    let radii_2 = Into::<crate::RoundedRectRadii>::into(radii)
      .abs()
      .clamp(shortest_side_length / 2.0);

    RoundedRect {
      rect: rect_2,
      radii: radii_2,
    }
  }

  #[inline]
  #[must_use]
  pub fn from_points(
    p0: impl Into<Point>,
    p1: impl Into<Point>,
    radii: impl Into<RoundedRectRadii>,
  ) -> RoundedRect {
    Rect::from_points(p0, p1).to_rounded_rect(radii)
  }

  #[inline]
  #[must_use]
  pub fn from_origin_size(
    origin: impl Into<Point>,
    size: impl Into<Size>,
    radii: impl Into<RoundedRectRadii>,
  ) -> RoundedRect {
    Rect::from_origin_size(origin, size).to_rounded_rect(radii)
  }

  #[inline]
  #[must_use]
  pub const fn width(&self) -> f64 {
    self.rect.width()
  }

  #[inline]
  #[must_use]
  pub const fn height(&self) -> f64 {
    self.rect.height()
  }

  #[inline(always)]
  #[must_use]
  pub const fn radii(&self) -> RoundedRectRadii {
    self.radii
  }

  #[inline(always)]
  #[must_use]
  pub const fn rect(&self) -> Rect {
    self.rect
  }

  #[inline(always)]
  #[must_use]
  pub const fn origin(&self) -> Point {
    self.rect.origin()
  }

  #[inline]
  #[must_use]
  pub const fn center(&self) -> Point {
    self.rect.center()
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    matches!(
      (self.rect.is_finite(), self.radii.is_finite()),
      (true, true)
    )
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    !matches!((self.rect.is_nan(), self.radii.is_nan()), (false, false))
  }
}

#[doc(hidden)]
pub struct RoundedRectPathIter {
  active: Option<ArcAppendIter>,
  rect: RectPathIter,
  arcs: core::array::IntoIter<ArcAppendIter, 4>,
}

impl Shape for RoundedRect {
  type PathElementsIter<'iter> = RoundedRectPathIter;

  fn path_elements(&self, tolerance: f64) -> RoundedRectPathIter {
    let radii = self.radii();

    let build_arc_iter = |i, center, radius| {
      let arc = Arc {
        center,
        radii: Vec2::new(radius, radius),
        start_angle: FRAC_PI_2 * f64::from(i),
        sweep_angle: FRAC_PI_2,
        x_rotation: 0.0,
      };
      arc.append_iter(tolerance)
    };

    let arcs = [
      build_arc_iter(
        2,
        Point::new(self.rect.x0 + radii.top_left, self.rect.y0 + radii.top_left),
        radii.top_left,
      ),
      build_arc_iter(
        3,
        Point::new(
          self.rect.x1 - radii.top_right,
          self.rect.y0 + radii.top_right,
        ),
        radii.top_right,
      ),
      build_arc_iter(
        0,
        Point::new(
          self.rect.x1 - radii.bottom_right,
          self.rect.y1 - radii.bottom_right,
        ),
        radii.bottom_right,
      ),
      build_arc_iter(
        1,
        Point::new(
          self.rect.x0 + radii.bottom_left,
          self.rect.y1 - radii.bottom_left,
        ),
        radii.bottom_left,
      ),
    ];

    let rect = RectPathIter(
      [
        PathEl::MoveTo(Point::new(self.rect.x0, self.rect.y0 + radii.top_left)),
        PathEl::LineTo(Point::new(self.rect.x1 - radii.top_right, self.rect.y0)),
        PathEl::LineTo(Point::new(self.rect.x1, self.rect.y1 - radii.bottom_right)),
        PathEl::LineTo(Point::new(self.rect.x0 + radii.bottom_left, self.rect.y1)),
        PathEl::ClosePath,
      ]
      .into_iter(),
    );

    RoundedRectPathIter {
      active: None,
      rect,
      arcs: arcs.into_iter(),
    }
  }

  #[inline]
  fn area(&self) -> f64 {
    let radii = self.radii();

    self.rect.area()
      + [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
      ]
      .iter()
      .map(|radius| (FRAC_PI_4 - 1.0) * radius * radius)
      .sum::<f64>()
  }

  #[inline]
  fn perimeter(&self, _accuracy: f64) -> f64 {
    let radii = self.radii();

    self.rect.perimeter(1.0)
      + ([
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
      ])
      .iter()
      .map(|radius| (-2.0 + FRAC_PI_2) * radius)
      .sum::<f64>()
  }

  #[inline]
  fn winding(&self, mut pt: Point) -> i32 {
    let center = self.center();

    pt.x -= center.x;
    pt.y -= center.y;

    let radii = self.radii();
    let radius = match (pt.x >= 0., pt.y >= 0.) {
      (false, false) => radii.top_left,
      (true, false) => radii.top_right,
      (false, true) => radii.bottom_left,
      (true, true) => radii.bottom_right,
    };

    let inside_half_width = (self.width() / 2.0 - radius).max(0.0);
    let inside_half_height = (self.height() / 2.0 - radius).max(0.0);

    let px = (pt.x.abs() - inside_half_width).max(0.0);
    let py = (pt.y.abs() - inside_half_height).max(0.0);

    let inside = px * px + py * py <= radius * radius;

    i32::from(inside)
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    self.rect.bounding_box()
  }

  #[inline(always)]
  fn as_rounded_rect(&self) -> Option<RoundedRect> {
    Some(*self)
  }
}

struct RectPathIter(core::array::IntoIter<PathEl, 5>);

impl Iterator for RectPathIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    self.0.next()
  }
}

impl Iterator for RoundedRectPathIter {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    match self.active.as_mut().and_then(Iterator::next) {
      Some(element) => Some(element),
      None => {
        self.active = self.arcs.next();
        self.rect.next()
      }
    }
  }
}

impl Add<Vec2> for RoundedRect {
  type Output = RoundedRect;

  #[inline]
  fn add(self, v: Vec2) -> RoundedRect {
    RoundedRect::from_rect(self.rect + v, self.radii)
  }
}

impl Sub<Vec2> for RoundedRect {
  type Output = RoundedRect;

  #[inline]
  fn sub(self, v: Vec2) -> RoundedRect {
    RoundedRect::from_rect(self.rect - v, self.radii)
  }
}

#[cfg(test)]
mod tests {
  use crate::{Circle, Point, Rect, RoundedRect, Shape};

  #[test]
  fn area() {
    let epsilon = 1e-9;

    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let rounded_rect = RoundedRect::new(0.0, 0.0, 100.0, 100.0, 0.0);
    assert!((rect.area() - rounded_rect.area()).abs() < epsilon);

    let circle = Circle::new((0.0, 0.0), 50.0);
    let rounded_circle = RoundedRect::new(0.0, 0.0, 100.0, 100.0, 50.0);
    assert!((circle.area() - rounded_circle.area()).abs() < epsilon);
  }

  #[test]
  fn winding() {
    let rect = RoundedRect::new(-5.0, -5.0, 10.0, 20.0, (5.0, 5.0, 5.0, 0.0));
    assert_eq!(rect.winding(Point::new(0.0, 0.0)), 1);
    assert_eq!(rect.winding(Point::new(-5.0, 0.0)), 1);
    assert_eq!(rect.winding(Point::new(0.0, 20.0)), 1);
    assert_eq!(rect.winding(Point::new(10.0, 20.0)), 0);
    assert_eq!(rect.winding(Point::new(-5.0, 20.0)), 1);
    assert_eq!(rect.winding(Point::new(-10.0, 0.0)), 0);

    let rect_2 = RoundedRect::new(-10.0, -20.0, 10.0, 20.0, 0.0);
    assert_eq!(rect_2.winding(Point::new(10.0, 20.0)), 1);
  }

  #[test]
  fn bez_conversion() {
    let rect = RoundedRect::new(-5.0, -5.0, 10.0, 20.0, 5.0);
    let p = rect.to_path(1e-9);

    let epsilon = 1e-7;
    assert!((rect.area() - p.area()).abs() < epsilon);
    assert_eq!(p.winding(Point::new(0.0, 0.0)), 1);
  }
}
