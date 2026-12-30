//! Quadratic Bézier splines.
//!
//! Copyright 2021 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT
use crate::Point;

use crate::QuadBez;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub struct QuadSpline(Vec<Point>);

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "QuadSpline preserves its signature because Kurbo clients use its return values directly"
  )
)]
impl QuadSpline {
  #[inline(always)]
  #[must_use]
  pub fn new(points: Vec<Point>) -> Self {
    Self(points)
  }

  #[inline(always)]
  #[must_use]
  pub fn points(&self) -> &[Point] {
    &self.0
  }

  #[inline(always)]
  #[must_use = "Path iteration is lazy. Consume the iterator to visit its elements."]
  pub fn to_quads(&self) -> impl Iterator<Item = QuadBez> + '_ {
    ToQuadBez {
      points: &self.0,
      previous: None,
    }
  }
}

struct ToQuadBez<'a> {
  points: &'a [Point],
  previous: Option<Point>,
}

impl Iterator for ToQuadBez<'_> {
  type Item = QuadBez;

  fn next(&mut self) -> Option<QuadBez> {
    let (first, rest) = self.points.split_first()?;
    let (&control, p2) = match rest {
      [control, last] => (control, *last),
      [control, next, _, ..] => (control, control.midpoint(*next)),
      [] | [_] => return None,
    };
    let p0 = *self.previous.get_or_insert(*first);
    self.previous = Some(p2);
    self.points = rest;
    Some(QuadBez {
      p0,
      p1: control,
      p2,
    })
  }
}

#[cfg(test)]
mod tests {
  use crate::{Point, QuadBez, QuadSpline};
  use alloc::{vec, vec::Vec};

  #[test]
  fn no_points_no_quads() {
    assert!(QuadSpline::new(Vec::new()).to_quads().next().is_none());
  }

  #[test]
  fn one_point_no_quads() {
    assert!(
      QuadSpline::new(vec![Point::new(1.0, 1.0)])
        .to_quads()
        .next()
        .is_none()
    );
  }

  #[test]
  fn two_points_no_quads() {
    assert!(
      QuadSpline::new(vec![Point::new(1.0, 1.0), Point::new(1.0, 1.0)])
        .to_quads()
        .next()
        .is_none()
    );
  }

  #[test]
  fn three_points_same_quad() {
    let p0 = Point::new(1.0, 1.0);
    let p1 = Point::new(2.0, 2.0);
    let p2 = Point::new(3.0, 3.0);
    assert_eq!(
      vec![QuadBez { p0, p1, p2 }],
      QuadSpline::new(vec![p0, p1, p2])
        .to_quads()
        .collect::<Vec<_>>()
    );
  }

  #[test]
  fn four_points_implicit_on_curve() {
    let p0 = Point::new(1.0, 1.0);
    let p1 = Point::new(3.0, 3.0);
    let p2 = Point::new(5.0, 5.0);
    let p3 = Point::new(8.0, 8.0);
    assert_eq!(
      vec![
        QuadBez {
          p0,
          p1,
          p2: p1.midpoint(p2)
        },
        QuadBez {
          p0: p1.midpoint(p2),
          p1: p2,
          p2: p3
        }
      ],
      QuadSpline::new(vec![p0, p1, p2, p3])
        .to_quads()
        .collect::<Vec<_>>()
    );
  }
}
