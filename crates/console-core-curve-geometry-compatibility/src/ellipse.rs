//! Implementation of ellipse shape.
//!
//! Copyright 2020 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::cmp::Ordering::{Equal, Greater, Less};
use core::f64::consts::PI;
use core::{
  iter,
  ops::{Add, Mul, Sub},
};

use crate::{Affine, Arc, ArcAppendIter, Circle, PathEl, Point, Rect, Shape, Vec2};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Ellipse {
  inner: Affine,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "Ellipse preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "Ellipse preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  allow(
    explicit024_no_swappable_params,
    reason = "Kurbo clients call Ellipse with the upstream positional argument order"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply Ellipse coordinates and curve parameters as f64"
  )
)]
impl Ellipse {
  #[inline]
  #[must_use]
  pub fn new(center: impl Into<Point>, radii: impl Into<Vec2>, x_rotation: f64) -> Ellipse {
    let center_2 = Into::<crate::Point>::into(center);
    let (cx, cy) = (center_2.x, center_2.y);
    let Vec2 { x: rx, y: ry } = Into::<crate::Vec2>::into(radii);

    {
      let Ok(value) = Ellipse::private_new(Vec2 { x: cx, y: cy }, rx, ry, x_rotation);
      value
    }
  }

  #[inline]
  #[must_use]
  pub fn from_rect(rect: Rect) -> Self {
    let center = rect.center().to_vec2();
    let half_size = rect.size() / 2.0;
    let (width, height) = (half_size.width, half_size.height);

    {
      let Ok(result) = Ellipse::private_new(center, width, height, 0.0);
      result
    }
  }

  #[inline(always)]
  #[must_use]
  pub const fn from_affine(affine: Affine) -> Self {
    Ellipse { inner: affine }
  }

  #[inline]
  #[must_use]
  pub fn with_center(self, new_center: impl Into<Point>) -> Ellipse {
    let center = Into::<crate::Point>::into(new_center);
    let (cx, cy) = (center.x, center.y);
    Ellipse {
      inner: self.inner.with_translation(Vec2 { x: cx, y: cy }),
    }
  }

  #[inline]
  #[must_use]
  pub fn with_radii(self, new_radii: Vec2) -> Ellipse {
    let rotation = {
      let Ok(result) = self.inner.svd();
      result
    }
    .1;
    let translation = self.inner.translation();

    {
      let Ok(result) = Ellipse::private_new(translation, new_radii.x, new_radii.y, rotation);
      result
    }
  }

  #[inline]
  #[must_use]
  pub fn with_rotation(self, rotation: f64) -> Ellipse {
    let scale = {
      let Ok(result) = self.inner.svd();
      result
    }
    .0;
    let translation = self.inner.translation();

    {
      let Ok(result) = Ellipse::private_new(translation, scale.x, scale.y, rotation);
      result
    }
  }

  #[inline]
  fn private_new(
    center: Vec2,
    scale_x: f64,
    scale_y: f64,
    x_rotation: f64,
  ) -> Result<Ellipse, console_core_never::Never> {
    Ok(Ellipse {
      inner: Affine::translate(center)
        * Affine::rotate(x_rotation)
        * Affine::scale_non_uniform(scale_x.abs(), scale_y.abs()),
    })
  }

  #[inline(always)]
  #[must_use]
  pub fn center(&self) -> Point {
    self.inner.translation().to_point()
  }

  #[inline]
  #[must_use]
  pub fn radii(&self) -> Vec2 {
    {
      let Ok(result) = self.inner.svd();
      result
    }
    .0
  }

  #[inline]
  #[must_use]
  pub fn major_radius(&self) -> f64 {
    {
      let Ok(result) = self.inner.svd();
      result
    }
    .0
    .x
  }

  #[inline]
  #[must_use]
  pub fn minor_radius(&self) -> f64 {
    {
      let Ok(result) = self.inner.svd();
      result
    }
    .0
    .y
  }

  #[inline]
  #[must_use]
  pub fn rotation(&self) -> f64 {
    {
      let Ok(result) = self.inner.svd();
      result
    }
    .1
  }

  #[inline]
  #[must_use]
  pub fn radii_and_rotation(&self) -> (Vec2, f64) {
    {
      let Ok(result) = self.inner.svd();
      result
    }
  }

  #[inline]
  #[must_use]
  pub const fn is_finite(&self) -> bool {
    self.inner.is_finite()
  }

  #[inline]
  #[must_use]
  pub const fn is_nan(&self) -> bool {
    self.inner.is_nan()
  }
}

impl Add<Vec2> for Ellipse {
  type Output = Ellipse;

  #[inline]
  fn add(self, v: Vec2) -> Ellipse {
    Ellipse {
      inner: self.inner.then_translate(v),
    }
  }
}

impl Sub<Vec2> for Ellipse {
  type Output = Ellipse;

  #[inline]
  fn sub(self, v: Vec2) -> Ellipse {
    Ellipse {
      inner: Affine::translate(-v) * self.inner,
    }
  }
}

impl Mul<Ellipse> for Affine {
  type Output = Ellipse;

  #[inline]
  fn mul(self, other: Ellipse) -> Self::Output {
    Ellipse {
      inner: self * other.inner,
    }
  }
}

impl From<Circle> for Ellipse {
  #[inline]
  fn from(circle: Circle) -> Self {
    Ellipse::new(circle.center, Vec2::splat(circle.radius), 0.0)
  }
}

impl Shape for Ellipse {
  type PathElementsIter<'iter> = iter::Chain<iter::Once<PathEl>, ArcAppendIter>;

  fn path_elements(&self, tolerance: f64) -> Self::PathElementsIter<'_> {
    let Ok((radii, x_rotation)) = self.inner.svd();
    Arc {
      center: self.center(),
      radii,
      start_angle: 0.0,
      sweep_angle: 2.0 * PI,
      x_rotation,
    }
    .path_elements(tolerance)
  }

  #[inline]
  fn area(&self) -> f64 {
    PI * self.inner.determinant().abs()
  }

  #[inline]
  fn perimeter(&self, accuracy: f64) -> f64 {
    let radii = self.radii();

    use core::num::FpCategory::Zero;

    match (radii.is_finite(), radii.x.classify(), radii.y.classify()) {
      (false, _, _) => return f64::NAN,
      (true, Zero, _) | (true, _, Zero) => return 4.0 * radii.x.max(radii.y),
      _ => {}
    }

    let Ok(bound) = kummer_elliptic_perimeter_range(radii);
    let Ok(length) = match bound.partial_cmp(&accuracy) {
      Some(Less | Equal) => kummer_elliptic_perimeter(radii),
      Some(Greater) | None => agm_elliptic_perimeter(
        console_core_curve_geometry::integration::Accuracy(accuracy),
        radii,
      ),
    };
    length
  }

  #[inline]
  fn winding(&self, pt: Point) -> i32 {
    let inv = self.inner.inverse();

    match ((inv * pt).to_vec2().hypot2()).partial_cmp(&(1.0)) {
      Some(Less) => 1,
      Some(Equal | Greater) | None => 0,
    }
  }

  #[inline]
  fn bounding_box(&self) -> Rect {
    let [a, b, c, d, cx, cy] = self.inner.as_coeffs();
    let (a2, b2, c2, d2) = (a * a, b * b, c * c, d * d);
    let range_x = (a2 + c2).sqrt();
    let range_y = (b2 + d2).sqrt();
    Rect::new(cx - range_x, cy - range_y, cx + range_x, cy + range_y)
  }
}

#[inline]
fn kummer_elliptic_perimeter(radii: Vec2) -> Result<f64, console_core_never::Never> {
  let Vec2 { x, y } = radii;
  let h = ((x - y) / (x + y)).powi(2);
  let h2 = h * h;
  let h3 = h2 * h;
  let h4 = h3 * h;
  let h5 = h4 * h;
  let h6 = h5 * h;

  let lower = PI
    + h * (PI / 4.)
    + h2 * (PI / 64.)
    + h3 * (PI / 256.)
    + h4 * (PI * 25. / 16384.)
    + h5 * (PI * 49. / 65536.)
    + h6 * (PI * 441. / 1048576.);

  Ok((x + y) * lower)
}

#[inline]
fn kummer_elliptic_perimeter_range(radii: Vec2) -> Result<f64, console_core_never::Never> {
  let Vec2 { x, y } = radii;
  let h = ((x - y) / (x + y)).powi(2);

  const BINOM_SQUARED_REMAINDER: f64 = 0.00101416479131503;

  Ok(PI * BINOM_SQUARED_REMAINDER * h.powi(7) * (x + y))
}

fn agm_elliptic_perimeter(
  console_core_curve_geometry::integration::Accuracy(accuracy): console_core_curve_geometry::integration::Accuracy<f64>,
  radii: Vec2,
) -> Result<f64, console_core_never::Never> {
  let Vec2 { x, y } = match radii.x.partial_cmp(&radii.y) {
    Some(Equal | Greater) => radii,
    Some(Less) | None => Vec2::new(radii.y, radii.x),
  };

  let accuracy_2 = accuracy / (2. * PI * x);

  let mut sum = 1.;
  let mut a = 1.;
  let mut g = y / x;
  let mut c = (1. - g.powi(2)).sqrt();
  let mut mul = 0.5;

  for _ in 0..f64::MANTISSA_DIGITS {
    let c2 = c.powi(2);

    let term = mul * c2;
    sum -= term;

    match (term).partial_cmp(&(accuracy_2 * g)) {
      Some(Less | Equal) => {
        sum -= term;
        break;
      }
      Some(Greater) | None => {}
    }

    mul *= 2.;

    c = (a - g) / 2.;
    let a_next = (a + g) / 2.;
    g = (a * g).sqrt();
    a = a_next;
  }

  Ok(2. * PI * x / a * sum)
}

#[cfg(test)]
mod tests {
  use crate::{Circle, Ellipse, Point, Shape};
  use core::f64::consts::PI;

  fn assert_approx_eq(
    AssertApproxEqArguments { x, y }: AssertApproxEqArguments<f64>,
  ) -> Result<(), console_core_never::Never> {
    assert!((x - y).abs() < 1e-7, "{x} != {y}");
    Ok(())
  }

  struct AssertApproxEqArguments<T> {
    x: T,
    y: T,
  }

  #[test]
  fn circular_perimeter() {
    for radius in [1.0, 0., 1.5, PI, 10.0, -1.0, 1_234_567_890.1] {
      let circle = Circle::new((0., 0.), radius);
      let ellipse = Ellipse::new((0., 0.), (radius, radius), 0.);

      let circle_p = circle.perimeter(0.);
      let ellipse_p = ellipse.perimeter(0.1);

      let epsilon = f64::EPSILON * 8. * circle_p.max(ellipse_p);
      assert!(
        (circle_p - ellipse_p).abs() <= epsilon,
        "Expected circular ellipse radius {ellipse_p} to be equal to circle radius {circle_p} for radius {radius}"
      );
    }
  }

  #[test]
  fn compare_perimeter_with_bez() {
    const EPSILON: f64 = 0.000_002;

    for radii in [
      (0.5, 1.),
      (2., 1.),
      (0.000_000_1, 1.),
      (0., 1.),
      (1., 0.),
      (-0.5, 1.),
      (-0.000_000_1, -1.),
    ] {
      let ellipse = Ellipse::new((0., 0.), radii, 0.);

      let ellipse_p = ellipse.perimeter(0.000_001);
      let Ok(bez_p) = ellipse.path_segments(0.000_000_25).perimeter(
        console_core_curve_geometry::integration::Accuracy(0.000_000_25),
      );

      assert!(
        (ellipse_p - bez_p).abs() < EPSILON,
        "Numerically approximated ellipse perimeter ({ellipse_p}) does not match bezier segment perimeter length ({bez_p}) for radii {radii:?}"
      );
    }
  }

  #[test]
  fn known_perimeter() {
    const ACCURACY: f64 = 0.000_000_000_001;

    for (radii, perimeter) in [
      ((0.5, 1.), 4.844_224_110_273_838),
      ((0.001, 1.), 4.000_015_588_104_688),
    ] {
      let ellipse = Ellipse::new((0., 0.), radii, 0.);

      let ellipse_p = ellipse.perimeter(ACCURACY);
      assert!(
        (ellipse_p - perimeter).abs() <= ACCURACY,
        "Numerically approximated ellipse perimeter ({ellipse_p}) does not match known perimeter ({perimeter}) radii {radii:?}"
      );
    }
  }

  #[test]
  fn area_sign() {
    let center = Point::new(5.0, 5.0);
    let e = Ellipse::new(center, (5.0, 5.0), 1.0);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: e.area(),
      y: 25.0 * PI,
    });
    let reversed = Ellipse::new(center, (5.0, 10.0), 1.0);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: reversed.area(),
      y: 50.0 * PI,
    });

    assert_eq!(reversed.winding(center), 1);

    let p = reversed.to_path(1e-9);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: reversed.area(),
      y: p.area(),
    });
    assert_eq!(reversed.winding(center), p.winding(center));

    let e_neg_radius = Ellipse::new(center, (-5.0, 10.0), 1.0);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: e_neg_radius.area(),
      y: 50.0 * PI,
    });

    assert_eq!(e_neg_radius.winding(center), 1);

    let p_neg_radius = e_neg_radius.to_path(1e-9);
    let Ok(()) = assert_approx_eq(self::AssertApproxEqArguments {
      x: e_neg_radius.area(),
      y: p_neg_radius.area(),
    });
    assert_eq!(e_neg_radius.winding(center), p_neg_radius.winding(center));
  }
}
