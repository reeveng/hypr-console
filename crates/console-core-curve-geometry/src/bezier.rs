//! Bézier arithmetic for callers that use their own coordinate precision or vector types.
//!
//! Where rendering depends on numerical parity, these operations retain the
//! caller's floating-point operation order.

use alloc::{vec, vec::Vec};
use console_core_iteration::reject::*;
use console_core_never::Never;
use core::cmp::Ordering::{Equal, Greater, Less};
use core::ops::{Add, Div, Mul, Sub};

use console_core_geometry::{Bounds, Point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parameter<T>(pub T);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weight<T>(pub T);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Intercept<T>(pub T);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflection<T> {
  pub endpoint: T,
  pub preceding: T,
}

#[inline]
pub fn quadratic_coefficients<T>([start, control, end]: [T; 3]) -> Result<[T; 3], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T>,
{
  let delta = control - start;
  Ok([end - (control + control) + start, delta + delta, start])
}

#[inline]
pub fn cubic_coefficients<T>(
  [start, first, second, end]: [T; 4],
  three: T,
) -> Result<[T; 4], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  Ok([
    end + three * (first - second) - start,
    three * (second - (first + first) + start),
    three * (first - start),
    start,
  ])
}

#[inline]
pub fn evaluate<T, const N: usize>(leading: T, remaining: [T; N], t: T) -> Result<T, Never>
where
  T: Copy + Add<Output = T> + Mul<Output = T>,
{
  Ok(
    remaining
      .into_iter()
      .fold(leading, |value, term| value * t + term),
  )
}

#[inline]
pub fn split_quadratic<T: Copy>(
  [start, control, end]: [T; 3],
  lerp: impl Fn(T, T) -> T,
) -> Result<[T; 5], Never> {
  let left = lerp(start, control);
  let right = lerp(control, end);
  Ok([start, left, lerp(left, right), right, end])
}

#[inline]
pub fn split_cubic<T: Copy>(
  [start, first, second, end]: [T; 4],
  lerp: impl Fn(T, T) -> T,
) -> Result<[T; 7], Never> {
  let a = lerp(start, first);
  let b = lerp(first, second);
  let c = lerp(second, end);
  let left = lerp(a, b);
  let right = lerp(b, c);
  Ok([start, a, left, lerp(left, right), right, c, end])
}

#[inline]
pub fn raise_quadratic<T>([start, control, end]: [T; 3], two_thirds: T) -> Result<[T; 4], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  Ok([
    start,
    start + two_thirds * (control - start),
    end + two_thirds * (control - end),
    end,
  ])
}

#[inline]
pub fn raise_quadratic_svg([start, control, end]: [f64; 3]) -> Result<[f64; 4], Never> {
  Ok([
    start,
    start + 2.0 * (control - start) / 3.0,
    end + 2.0 * (control - end) / 3.0,
    end,
  ])
}

#[inline]
pub fn reflected_control(
  Reflection {
    endpoint,
    preceding,
  }: Reflection<f64>,
) -> Result<f64, Never> {
  Ok(endpoint + (endpoint - preceding))
}

#[inline]
pub fn quadratic_extremum<T>([start, control, end]: [T; 3]) -> Result<[T; 2], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T>,
{
  Ok([start - control, start - control - control + end])
}

#[inline]
pub fn quadratic_intercept_coefficients(
  [start, control, end]: [f32; 3],
  Intercept(intercept): Intercept<f32>,
) -> Result<[f32; 3], Never> {
  let Ok([_, leading]) = quadratic_extremum([start, control, end]);
  Ok([leading, 2.0 * (control - start), start - intercept])
}

#[inline]
pub fn projected_quadratic_coefficients(
  [start, control, end]: [f32; 3],
) -> Result<[f32; 3], Never> {
  Ok([
    end + (start - 2.0 * control),
    2.0 * (control - start),
    start,
  ])
}

#[inline]
pub fn quadratic_control_offset([start, control, end]: [f32; 3]) -> Result<f32, Never> {
  Ok((start + end) * 0.5 - control)
}

#[inline]
pub fn cubic_control_offsets<T>(
  [p0, p1, p2, p3]: [T; 4],
  third: T,
  two_thirds: T,
) -> Result<[T; 2], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  Ok([
    p1 - (third * p3 + two_thirds * p0),
    p2 - (third * p0 + two_thirds * p3),
  ])
}

#[inline]
pub fn cubic_derivative_coefficients<T>(
  [a, b, c, d]: [T; 4],
  two: T,
  three: T,
) -> Result<[T; 3], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  Ok([d - a + three * (b - c), two * (a - b - b + c), b - a])
}

#[inline]
pub fn quadratic_tangent<T>([start, control, end]: [T; 3], t: T) -> Result<T, Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  let difference = control - start;
  let tangent = (end - control - difference) * t + difference;
  Ok(tangent + tangent)
}

#[inline]
pub fn scaled_cubic_tangent<T>(
  [start, first, second, end]: [T; 4],
  t: T,
  three: T,
) -> Result<T, Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  let leading = end + three * (first - second) - start;
  let middle = second - (first + first) + start;
  evaluate(leading, [middle + middle, first - start], t)
}

#[inline]
pub fn cubic_speed_extrema_coefficients(
  [start, first, second, end]: [f32; 4],
) -> Result<[f32; 4], Never> {
  let a = first - start;
  let b = second - 2.0 * first + start;
  let c = end + 3.0 * (first - second) - start;
  Ok([c * c, 3.0 * b * c, 2.0 * b * b + c * a, a * b])
}

#[inline]
pub fn cubic_inflection_coefficients<T>(
  x: [T; 4],
  y: [T; 4],
  two: T,
  three: T,
) -> Result<[T; 3], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  let differences = |[start, first, second, end]: [T; 4]| {
    [
      first - start,
      second - two * first + start,
      end + three * (first - second) - start,
    ]
  };
  let [ax, bx, cx] = differences(x);
  let [ay, by, cy] = differences(y);
  Ok([bx * cy - by * cx, ax * cy - ay * cx, ax * by - ay * bx])
}

pub fn cubic_bounds_for_svg([p0, p1, p2, p3]: [Point<f64>; 4]) -> Result<Bounds<f64>, Never> {
  let coordinates_x = [p0.x, p1.x, p2.x, p3.x];
  let coordinates_y = [p0.y, p1.y, p2.y, p3.y];
  let Ok(x_2) = svg_coefficients(coordinates_x);
  let Ok(y_2) = svg_coefficients(coordinates_y);
  let Ok(mut bounds) = Bounds::<f64>::from_points(p0, p3);

  for axis in [x_2, y_2] {
    let Ok(roots) = svg_extrema(axis);

    for t in roots.into_iter().flatten() {
      let [a, b, c, d] = x_2;
      let [e, f, g, h] = y_2;
      let Ok(x) = evaluate(a, [b, c, d], t);
      let Ok(y) = evaluate(e, [f, g, h], t);
      bounds.x0 = bounds.x0.min(x);
      bounds.y0 = bounds.y0.min(y);
      bounds.x1 = bounds.x1.max(x);
      bounds.y1 = bounds.y1.max(y);
    }
  }

  Ok(bounds)
}

fn svg_coefficients([p0, p1, p2, p3]: [f64; 4]) -> Result<[f64; 4], Never> {
  Ok([
    -p0 + 3.0 * p1 - 3.0 * p2 + p3,
    3.0 * p0 - 6.0 * p1 + 3.0 * p2,
    -3.0 * p0 + 3.0 * p1,
    p0,
  ])
}

fn svg_extrema([a, b, c, _]: [f64; 4]) -> Result<[Option<f64>; 2], Never> {
  const EPSILON: f64 = 1e-12;
  let a_2 = 3.0 * a;
  let b_2 = 2.0 * b;
  let roots = match (a_2.abs()).partial_cmp(&(EPSILON)) {
    Some(Less | Equal) => [(b_2.abs() > EPSILON).then(|| -c / b_2), None],
    Some(Greater) | None => {
      let discriminant = b_2 * b_2 - 4.0 * a_2 * c;
      let tolerance = EPSILON * (b_2 * b_2 + (4.0 * a_2 * c).abs() + 1.0);

      match (discriminant).partial_cmp(&(-tolerance)) {
        Some(Equal | Greater) => {
          let root = libm::sqrt(discriminant.max(0.0));
          [
            Some((-b_2 + root) / (2.0 * a_2)),
            Some((-b_2 - root) / (2.0 * a_2)),
          ]
        }
        Some(Less) | None => [None, None],
      }
    }
  };
  Ok(roots.map(|root| root.reject(|&t| !matches!((t > 0.0, t < 1.0), (true, true)))))
}

#[inline]
pub fn split_cubic_in_half([a, b, c, d]: [f64; 4]) -> Result<[f64; 7], Never> {
  Ok([
    a,
    (a + b) / 2.0,
    (a + 2.0 * b + c) / 4.0,
    (a + 3.0 * (b + c) + d) / 8.0,
    (b + 2.0 * c + d) / 4.0,
    (c + d) / 2.0,
    d,
  ])
}

#[inline]
pub fn evaluate_cubic_bernstein(
  [p0, p1, p2, p3]: [Point<f64>; 4],
  Parameter(t): Parameter<f64>,
) -> Result<Point<f64>, Never> {
  let opposite = 1.0 - t;
  let opposite2 = opposite * opposite;
  let a = opposite2 * opposite;
  let b = 3.0 * opposite2 * t;
  let t2 = t * t;
  let c = 3.0 * opposite * t2;
  let d = t2 * t;
  Ok(Point {
    x: a * p0.x + b * p1.x + c * p2.x + d * p3.x,
    y: a * p0.y + b * p1.y + c * p2.y + d * p3.y,
  })
}

#[inline]
pub fn quadratic_speed_extremum(x: [f32; 3], y: [f32; 3]) -> Result<[f32; 2], Never> {
  let [start_x, control_x, _] = x;
  let [start_y, control_y, _] = y;
  let Ok([_, bx]) = quadratic_extremum(x);
  let Ok([_, by]) = quadratic_extremum(y);
  let ax = control_x - start_x;
  let ay = control_y - start_y;
  Ok([-(ax * bx + ay * by), bx * bx + by * by])
}

#[inline]
pub fn cubic_intercept_coefficients(
  [start, first, second, end]: [f64; 4],
  Intercept(intercept): Intercept<f64>,
) -> Result<[f64; 4], Never> {
  let mut a = end;
  let mut b = second * 3.0;
  let mut c = first * 3.0;
  a -= start - c + b;
  b += 3.0 * start - 2.0 * c;
  c -= 3.0 * start;
  Ok([a, b, c, start - intercept])
}

#[inline]
pub fn cubic_offset_coefficients(
  [start, first, second, end]: [f32; 4],
) -> Result<[f32; 3], Never> {
  Ok([
    end + 3.0 * (first - second) - start,
    3.0 * (second - first - first + start),
    3.0 * (first - start),
  ])
}

#[inline]
pub fn cubic_control_deviation<T>([p0, p1, p2, p3]: [T; 4], two: T, three: T) -> Result<T, Never>
where
  T: Copy + PartialOrd + Sub<Output = T> + Mul<Output = T>,
{
  let first = three * p1 - two * p0 - p3;
  let last = three * p2 - two * p3 - p0;
  let first_2 = first * first;
  let last_2 = last * last;

  Ok(match (first_2).partial_cmp(&(last_2)) {
    Some(Less) => last_2,
    Some(Equal | Greater) | None => first_2,
  })
}

#[inline]
pub fn cardinal_controls<T>(
  [p0, p1, p2, p3]: [T; 4],
  scale: T,
  divisor: T,
) -> Result<[T; 2], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T> + Div<Output = T>,
{
  Ok([
    p1 + (scale * p2 - scale * p0) / divisor,
    p2 + (scale * p1 - scale * p3) / divisor,
  ])
}

#[inline]
pub fn catmull_rom_controls(
  [p0, p1, p2, p3]: [f64; 4],
  Weight(tension): Weight<f64>,
) -> Result<[f64; 2], Never> {
  Ok([p1 + (p2 - p0) * tension, p2 - (p3 - p1) * tension])
}

#[inline]
pub fn scaled_cardinal_controls(
  [p0, p1, p2, p3]: [f64; 4],
  Weight(scale): Weight<f64>,
) -> Result<[f64; 2], Never> {
  Ok([p1 + scale * (p2 - p0), p2 + scale * (p1 - p3)])
}

#[inline]
pub fn bowed_line_controls<T>(
  [start, end]: [T; 2],
  displaced_start: T,
  position: T,
  two: T,
) -> Result<[T; 2], Never>
where
  T: Copy + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
  let chord = end - start;
  Ok([
    displaced_start + chord * position,
    displaced_start + two * chord * position,
  ])
}

#[inline]
pub fn rational_quadratic_half<T>(
  [start, control, end]: [T; 3],
  weight: T,
  scale: T,
  half: T,
) -> Result<[T; 3], Never>
where
  T: Copy + Add<Output = T> + Mul<Output = T>,
{
  let weighted = weight * control;
  Ok([
    (start + weighted) * scale,
    (start + (weighted + weighted) + end) * scale * half,
    (weighted + end) * scale,
  ])
}

#[inline]
pub fn rational_quadratic_midpoint(
  [start, control, end]: [f32; 3],
  Weight(weight): Weight<f32>,
) -> Result<f64, Never> {
  let weight_2 = f64::from(weight);
  let doubled = weight_2 * 2.0;
  let scale = 1.0 / (1.0 + weight_2) * 0.5;
  Ok((f64::from(start) + doubled * f64::from(control) + f64::from(end)) * scale)
}

#[inline]
pub fn rational_quadratic_error(
  x: [f32; 3],
  y: [f32; 3],
  Weight(weight): Weight<f32>,
) -> Result<f32, Never> {
  let offset = weight - 1.0;
  let factor = offset / (4.0 * (2.0 + offset));
  let deviation = |[start, control, end]: [f32; 3]| factor * (start - 2.0 * control + end);
  let x_2 = deviation(x);
  let y_2 = deviation(y);
  let squared = x_2 * x_2 + y_2 * y_2;
  let length = libm::sqrtf(squared);
  Ok(length)
}

#[inline]
pub fn basis_start([first, second]: [f64; 2]) -> Result<f64, Never> {
  Ok((5.0 * first + second) / 6.0)
}

#[inline]
pub fn basis_span([previous, current, next]: [f64; 3]) -> Result<[f64; 3], Never> {
  Ok([
    (2.0 * previous + current) / 3.0,
    (previous + 2.0 * current) / 3.0,
    (previous + 4.0 * current + next) / 6.0,
  ])
}

pub fn natural_controls(knots: &[f64]) -> Result<(Vec<f64>, Vec<f64>), Never> {
  let (start, next, interior, end) = match knots {
    [] | [_] => return Ok((Vec::new(), Vec::new())),
    [start, end] => {
      let first = (start + end) / 2.0;
      return Ok((vec![first], vec![(end + first) / 2.0]));
    }
    [start, next, interior @ .., end] => (*start, *next, interior, *end),
  };
  let mut rows = Vec::new();
  let mut diagonal = 2.0;
  let mut rhs = start + 2.0 * next;
  let mut knot = next;

  for &right in interior {
    let left = knot;
    rows.push((diagonal, rhs, left));
    let pivot = 1.0 / diagonal;
    diagonal = 4.0 - pivot;
    rhs = 4.0 * left + 2.0 * right - pivot * rhs;
    knot = right;
  }

  rows.push((diagonal, rhs, knot));
  let pivot = 2.0 / diagonal;
  let mut control = (8.0 * knot + end - pivot * rhs) / (7.0 - pivot);
  let mut first = vec![control];
  let mut second = vec![(end + control) / 2.0];

  for (pivot_diagonal, reduced, endpoint) in rows.into_iter().rev() {
    second.push(2.0 * endpoint - control);
    control = (reduced - control) / pivot_diagonal;
    first.push(control);
  }

  first.reverse();
  second.reverse();
  Ok((first, second))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn natural_spline_endpoints_and_linear_knots() {
    assert_eq!(natural_controls(&[]), Ok((vec![], vec![])));
    assert_eq!(natural_controls(&[1.0]), Ok((vec![], vec![])));
    assert_eq!(natural_controls(&[0.0, 4.0]), Ok((vec![2.0], vec![3.0])));
    assert_eq!(
      natural_controls(&[0.0, 3.0, 6.0, 9.0]),
      Ok((vec![1.0, 4.0, 7.0], vec![2.0, 5.0, 8.0]))
    );
  }
}
