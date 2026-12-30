//! Preserve the Bézier function signatures used by the Mermaid renderer and sketches.
//! The numerical operations in console-core-curve-geometry keep their typed results.
#![cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Mermaid destructures control points and consumes coordinates directly. These adapters unpack only results with an uninhabited error type."
  )
)]

use crate::{CubicBez, Point, Rect};
use alloc::vec::Vec;
use console_core_curve_geometry::bezier::{self, Parameter, Reflection, Weight};
use console_core_never::Never;
use core::ops::{Add, Div, Mul, Sub};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[must_use]
pub fn cubic_bounds_for_svg(curve: CubicBez) -> Rect {
  let CubicBez { p0, p1, p2, p3 } = curve;
  let Ok(bounds) = bezier::cubic_bounds_for_svg([*p0, *p1, *p2, *p3]);
  Rect::from(bounds)
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the sequence renderer samples a cubic at scalar fractions of its parameter interval"
  )
)]
#[must_use]
pub fn evaluate_cubic_bernstein(curve: CubicBez, t: f64) -> Point {
  let CubicBez { p0, p1, p2, p3 } = curve;
  let Ok(point) = bezier::evaluate_cubic_bernstein([*p0, *p1, *p2, *p3], Parameter(t));
  Point::from(point)
}

#[must_use]
pub fn split_cubic<T: Copy>(points: [T; 4], lerp: impl Fn(T, T) -> T) -> [T; 7] {
  let Ok(split) = bezier::split_cubic(points, lerp);
  split
}

#[must_use]
pub fn raise_quadratic<T>(points: [T; 3], two_thirds: T) -> [T; 4]
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  let Ok(cubic) = bezier::raise_quadratic(points, two_thirds);
  cubic
}

#[must_use]
pub fn raise_quadratic_svg(points: [f64; 3]) -> [f64; 4] {
  let Ok(cubic) = bezier::raise_quadratic_svg(points);
  cubic
}

#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  expect(
    explicit024_no_swappable_params,
    reason = "the SVG sketch parser passes its endpoint before the preceding control coordinate"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the SVG sketch parser supplies one axis of the path in SVG user units"
  )
)]
#[must_use]
pub fn reflected_control(endpoint: f64, preceding: f64) -> f64 {
  let Ok(control) = bezier::reflected_control(Reflection {
    endpoint,
    preceding,
  });
  control
}

#[must_use]
pub fn cubic_control_deviation<T>(points: [T; 4], two: T, three: T) -> T
where
  T: Copy + PartialOrd + Sub<Output = T> + Mul<Output = T>,
{
  let Ok(deviation) = bezier::cubic_control_deviation(points, two, three);
  deviation
}

#[must_use]
pub fn cardinal_controls<T>(points: [T; 4], scale: T, divisor: T) -> [T; 2]
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T> + Div<Output = T>,
{
  let Ok(controls) = bezier::cardinal_controls(points, scale, divisor);
  controls
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the radar renderer passes a dimensionless tension for each axis"
  )
)]
#[must_use]
pub fn catmull_rom_controls(points: [f64; 4], tension: f64) -> [f64; 2] {
  let Ok(controls) = bezier::catmull_rom_controls(points, Weight(tension));
  controls
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the diagram renderer supplies its dimensionless cardinal scale as a scalar"
  )
)]
#[must_use]
pub fn scaled_cardinal_controls(points: [f64; 4], scale: f64) -> [f64; 2] {
  let Ok(controls) = bezier::scaled_cardinal_controls(points, Weight(scale));
  controls
}

#[must_use]
pub fn bowed_line_controls<T>(points: [T; 2], displaced_start: T, position: T, two: T) -> [T; 2]
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  let Ok(controls) = bezier::bowed_line_controls(points, displaced_start, position, two);
  controls
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the basis renderer constructs a point from separate scalar x and y coordinates"
  )
)]
#[must_use]
pub fn basis_start(points: [f64; 2]) -> f64 {
  let Ok(start) = bezier::basis_start(points);
  start
}

#[must_use]
pub fn basis_span(points: [f64; 3]) -> [f64; 3] {
  let Ok(span) = bezier::basis_span(points);
  span
}

#[must_use]
pub fn natural_controls(knots: &[f64]) -> (Vec<f64>, Vec<f64>) {
  let Ok(controls) = bezier::natural_controls(knots);
  controls
}

#[must_use]
pub fn elliptical_controls(
  start: Point,
  end: Point,
  radii: crate::Vec2,
  angles: [f64; 2],
) -> [Point; 2] {
  let [first, last] = angles;
  let tangent = ((last - first) / 4.0).tan();
  let hx = 4.0 / 3.0 * radii.x * tangent;
  let hy = 4.0 / 3.0 * radii.y * tangent;
  [
    Point::new(
      2.0 * start.x - (start.x + hx * first.sin()),
      2.0 * start.y - (start.y - hy * first.cos()),
    ),
    Point::new(end.x + hx * last.sin(), end.y - hy * last.cos()),
  ]
}

#[must_use]
pub fn hermite_controls(start: Point, end: Point, slopes: [f64; 2]) -> [Point; 2] {
  let [first, second] = slopes;
  let dx = (end.x - start.x) / 3.0;
  [
    Point::new(start.x + dx, start.y + dx * first),
    Point::new(end.x - dx, end.y - dx * second),
  ]
}

#[must_use]
pub fn horizontal_controls(start: Point, end: Point) -> [Point; 2] {
  let midpoint = start.midpoint(end).x;
  [Point::new(midpoint, start.y), Point::new(midpoint, end.y)]
}

#[must_use]
pub fn vertical_controls(start: Point, end: Point) -> [Point; 2] {
  let midpoint = start.midpoint(end).y;
  [Point::new(start.x, midpoint), Point::new(end.x, midpoint)]
}

#[must_use]
pub fn nonuniform_catmull_rom_controls(
  [previous, start, end, next]: [Point; 4],
  [[l01, l01_sq], [l12, l12_sq], [l23, l23_sq]]: [[f64; 2]; 3],
) -> [Point; 2] {
  let Ok(first) = control([previous, start, end], [[l01, l01_sq], [l12, l12_sq]]);
  let Ok(second) = control([next, end, start], [[l23, l23_sq], [l12, l12_sq]]);
  [first, second]
}

fn control(
  [outside, origin, inside]: [Point; 3],
  [[a, a2], [b, b2]]: [[f64; 2]; 2],
) -> Result<Point, Never> {
  let divisor = 3.0 * a * (a + b);

  match (a > 1e-12, divisor.classify()) {
    (true, core::num::FpCategory::Normal | core::num::FpCategory::Subnormal) => {
      let scale = 2.0 * a2 + 3.0 * a * b + b2;
      Ok(Point::new(
        (origin.x * scale - outside.x * b2 + inside.x * a2) / divisor,
        (origin.y * scale - outside.y * b2 + inside.y * a2) / divisor,
      ))
    }
    _ => Ok(origin),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn diagram_coordinates_keep_their_order() {
    let reflection: fn(f64, f64) -> f64 = reflected_control;
    assert_eq!(reflection(5.0, 3.0), 7.0);
    assert_eq!(basis_start([3.0, 9.0]), 4.0);
    assert_eq!(catmull_rom_controls([0.0, 1.0, 4.0, 5.0], 0.25), [2.0, 3.0]);
    assert_eq!(
      scaled_cardinal_controls([0.0, 1.0, 4.0, 5.0], 0.25),
      [2.0, 3.0]
    );
  }

  #[test]
  fn axis_controls_keep_finite_midpoints() {
    let first = Point::new(f64::MAX, 2.0);
    let last = Point::new(f64::MAX, 8.0);
    assert_eq!(horizontal_controls(first, last), [first, last]);
    assert_eq!(
      vertical_controls(first, last),
      [Point::new(f64::MAX, 5.0); 2]
    );
  }

  #[test]
  fn diagram_curves_preserve_endpoints_and_bounds() {
    let curve = CubicBez::new((1.0, 2.0), (3.0, 4.0), (5.0, 6.0), (7.0, 8.0));
    assert_eq!(evaluate_cubic_bernstein(curve, 0.0), curve.p0);
    assert_eq!(evaluate_cubic_bernstein(curve, 0.5), Point::new(4.0, 5.0));
    assert_eq!(evaluate_cubic_bernstein(curve, 1.0), curve.p3);
    assert_eq!(cubic_bounds_for_svg(curve), Rect::new(1.0, 2.0, 7.0, 8.0));
  }
}
