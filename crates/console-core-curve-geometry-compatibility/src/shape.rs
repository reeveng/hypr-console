//! A generic trait for shapes.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{BezPath, Circle, Line, PathEl, Point, Rect, RoundedRect, Segments, segments};

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Shape preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Shape preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Shape coordinates and curve parameters as f64"
  )
)]
pub trait Shape {
  type PathElementsIter<'iter>: Iterator<Item = PathEl> + 'iter
  where
    Self: 'iter;

  fn path_elements(&self, tolerance: f64) -> Self::PathElementsIter<'_>;

  #[must_use]
  fn to_path(&self, tolerance: f64) -> BezPath {
    self.path_elements(tolerance).collect()
  }

  #[must_use]
  fn into_path(self, tolerance: f64) -> BezPath
  where
    Self: Sized,
  {
    self.to_path(tolerance)
  }

  #[must_use]
  fn path_segments(&self, tolerance: f64) -> Segments<Self::PathElementsIter<'_>> {
    segments(self.path_elements(tolerance))
  }

  fn area(&self) -> f64;

  fn perimeter(&self, accuracy: f64) -> f64;

  fn winding(&self, pt: Point) -> i32;

  #[must_use]
  fn contains(&self, pt: Point) -> bool {
    self.winding(pt) != 0
  }

  fn bounding_box(&self) -> Rect;

  #[must_use]
  fn as_line(&self) -> Option<Line> {
    None
  }

  #[must_use]
  fn as_rect(&self) -> Option<Rect> {
    None
  }

  #[must_use]
  fn as_rounded_rect(&self) -> Option<RoundedRect> {
    None
  }

  #[must_use]
  fn as_circle(&self) -> Option<Circle> {
    None
  }

  #[must_use]
  fn as_path_slice(&self) -> Option<&[PathEl]> {
    None
  }
}

impl<'a, T: Shape> Shape for &'a T {
  type PathElementsIter<'iter>
    = T::PathElementsIter<'iter>
  where
    T: 'iter,
    'a: 'iter;

  fn path_elements(&self, tolerance: f64) -> Self::PathElementsIter<'_> {
    (*self).path_elements(tolerance)
  }

  fn to_path(&self, tolerance: f64) -> BezPath {
    (*self).to_path(tolerance)
  }

  fn path_segments(&self, tolerance: f64) -> Segments<Self::PathElementsIter<'_>> {
    (*self).path_segments(tolerance)
  }

  fn area(&self) -> f64 {
    (*self).area()
  }

  fn perimeter(&self, accuracy: f64) -> f64 {
    (*self).perimeter(accuracy)
  }

  fn winding(&self, pt: Point) -> i32 {
    (*self).winding(pt)
  }

  fn bounding_box(&self) -> Rect {
    (*self).bounding_box()
  }

  fn as_line(&self) -> Option<Line> {
    (*self).as_line()
  }

  fn as_rect(&self) -> Option<Rect> {
    (*self).as_rect()
  }

  fn as_rounded_rect(&self) -> Option<RoundedRect> {
    (*self).as_rounded_rect()
  }

  fn as_circle(&self) -> Option<Circle> {
    (*self).as_circle()
  }

  fn as_path_slice(&self) -> Option<&[PathEl]> {
    (*self).as_path_slice()
  }
}
