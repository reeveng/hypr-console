//! A transformation that includes both scale and translation.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use core::ops::{Add, AddAssign, Mul, MulAssign, Sub, SubAssign};

use crate::{
  Affine, Circle, CubicBez, Line, Point, QuadBez, Rect, RoundedRect, RoundedRectRadii, Vec2,
};

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply TranslateScale coordinates and curve parameters as f64"
  )
)]
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TranslateScale {
  pub translation: Vec2,
  pub scale: f64,
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "TranslateScale preserves its signature because Kurbo clients use its return values directly"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit007_no_bool_return",
  allow(
    explicit007_no_bool_return,
    reason = "TranslateScale preserves its signature because Kurbo callers use these predicates directly in iterator adapters and geometric tests"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  allow(
    explicit067_no_unit_less_quantity,
    reason = "Kurbo clients supply TranslateScale coordinates and curve parameters as f64"
  )
)]
impl TranslateScale {
  #[inline(always)]
  #[must_use]
  pub const fn new(translation: Vec2, scale: f64) -> TranslateScale {
    TranslateScale { translation, scale }
  }

  #[inline(always)]
  #[must_use]
  pub const fn scale(s: f64) -> TranslateScale {
    TranslateScale::new(Vec2::ZERO, s)
  }

  #[inline(always)]
  #[must_use]
  pub fn translate(translation: impl Into<Vec2>) -> TranslateScale {
    TranslateScale::new(Into::<crate::Vec2>::into(translation), 1.0)
  }

  #[inline]
  #[must_use]
  pub fn from_scale_about(scale: f64, focus: impl Into<Point>) -> Self {
    let focus_2 = Into::<crate::Point>::into(focus).to_vec2();
    let translation = focus_2 - focus_2 * scale;
    Self::new(translation, scale)
  }

  #[inline]
  #[must_use]
  pub fn inverse(self) -> TranslateScale {
    let scale_recip = self.scale.recip();
    TranslateScale {
      translation: self.translation * -scale_recip,
      scale: scale_recip,
    }
  }

  #[inline]
  #[must_use]
  pub fn is_finite(&self) -> bool {
    matches!(
      (self.translation.is_finite(), self.scale.is_finite()),
      (true, true)
    )
  }

  #[inline]
  #[must_use]
  pub fn is_nan(&self) -> bool {
    !matches!(
      (self.translation.is_nan(), self.scale.is_nan()),
      (false, false)
    )
  }
}

impl Default for TranslateScale {
  #[inline(always)]
  fn default() -> TranslateScale {
    TranslateScale::new(Vec2::ZERO, 1.0)
  }
}

impl From<TranslateScale> for Affine {
  #[inline(always)]
  fn from(ts: TranslateScale) -> Affine {
    let TranslateScale { translation, scale } = ts;
    Affine::new([scale, 0.0, 0.0, scale, translation.x, translation.y])
  }
}

impl Mul<Point> for TranslateScale {
  type Output = Point;

  #[inline]
  fn mul(self, other: Point) -> Point {
    (self.scale * other.to_vec2()).to_point() + self.translation
  }
}

impl Mul for TranslateScale {
  type Output = TranslateScale;

  #[inline]
  fn mul(self, other: TranslateScale) -> TranslateScale {
    TranslateScale {
      translation: self.translation + self.scale * other.translation,
      scale: self.scale * other.scale,
    }
  }
}

impl MulAssign for TranslateScale {
  #[inline]
  fn mul_assign(&mut self, other: TranslateScale) {
    *self = self.mul(other);
  }
}

impl Mul<TranslateScale> for f64 {
  type Output = TranslateScale;

  #[inline]
  fn mul(self, other: TranslateScale) -> TranslateScale {
    TranslateScale {
      translation: other.translation * self,
      scale: other.scale * self,
    }
  }
}

impl Add<Vec2> for TranslateScale {
  type Output = TranslateScale;

  #[inline]
  fn add(self, other: Vec2) -> TranslateScale {
    TranslateScale {
      translation: self.translation + other,
      scale: self.scale,
    }
  }
}

impl Add<TranslateScale> for Vec2 {
  type Output = TranslateScale;

  #[inline]
  fn add(self, other: TranslateScale) -> TranslateScale {
    other + self
  }
}

impl AddAssign<Vec2> for TranslateScale {
  #[inline]
  fn add_assign(&mut self, other: Vec2) {
    *self = self.add(other);
  }
}

impl Sub<Vec2> for TranslateScale {
  type Output = TranslateScale;

  #[inline]
  fn sub(self, other: Vec2) -> TranslateScale {
    TranslateScale {
      translation: self.translation - other,
      scale: self.scale,
    }
  }
}

impl SubAssign<Vec2> for TranslateScale {
  #[inline]
  fn sub_assign(&mut self, other: Vec2) {
    *self = self.sub(other);
  }
}

impl Mul<Circle> for TranslateScale {
  type Output = Circle;

  #[inline]
  fn mul(self, other: Circle) -> Circle {
    Circle::new(self * other.center, self.scale * other.radius)
  }
}

impl Mul<Line> for TranslateScale {
  type Output = Line;

  #[inline]
  fn mul(self, other: Line) -> Line {
    Line::new(self * other.p0, self * other.p1)
  }
}

impl Mul<Rect> for TranslateScale {
  type Output = Rect;

  #[inline]
  fn mul(self, other: Rect) -> Rect {
    let pt0 = self * Point::new(other.x0, other.y0);
    let pt1 = self * Point::new(other.x1, other.y1);
    <crate::rect::Rect as core::convert::From<(crate::point::Point, crate::point::Point)>>::from(
      (pt0, pt1),
    )
  }
}

impl Mul<RoundedRect> for TranslateScale {
  type Output = RoundedRect;

  #[inline]
  fn mul(self, other: RoundedRect) -> RoundedRect {
    RoundedRect::from_rect(self * other.rect(), self * other.radii())
  }
}

impl Mul<RoundedRectRadii> for TranslateScale {
  type Output = RoundedRectRadii;

  #[inline]
  fn mul(self, other: RoundedRectRadii) -> RoundedRectRadii {
    RoundedRectRadii::new(
      self.scale * other.top_left,
      self.scale * other.top_right,
      self.scale * other.bottom_right,
      self.scale * other.bottom_left,
    )
  }
}

impl Mul<QuadBez> for TranslateScale {
  type Output = QuadBez;

  #[inline]
  fn mul(self, other: QuadBez) -> QuadBez {
    QuadBez::new(self * other.p0, self * other.p1, self * other.p2)
  }
}

impl Mul<CubicBez> for TranslateScale {
  type Output = CubicBez;

  #[inline]
  fn mul(self, other: CubicBez) -> CubicBez {
    CubicBez::new(
      self * other.p0,
      self * other.p1,
      self * other.p2,
      self * other.p3,
    )
  }
}

#[cfg(test)]
mod tests {
  use crate::{Affine, Point, TranslateScale, Vec2};

  fn assert_near(p0: Point, p1: Point) -> Result<(), console_core_never::Never> {
    assert!((p1 - p0).hypot() < 1e-9, "{p0:?} != {p1:?}");
    Ok(())
  }

  #[test]
  fn translate_scale() {
    let p = Point::new(3.0, 4.0);
    let ts = TranslateScale::new(Vec2::new(5.0, 6.0), 2.0);

    let Ok(()) = assert_near(ts * p, Point::new(11.0, 14.0));
  }

  #[test]
  fn conversions() {
    let p = Point::new(3.0, 4.0);
    let s = 2.0;
    let t = Vec2::new(5.0, 6.0);
    let ts = TranslateScale::new(t, s);

    let a: Affine = crate::Affine::from(ts);
    let Ok(()) = assert_near(ts * p, a * p);

    let Ok(()) = assert_near((s * p.to_vec2()).to_point(), TranslateScale::scale(s) * p);
    let Ok(()) = assert_near(p + t, TranslateScale::translate(t) * p);
  }

  #[test]
  fn inverse() {
    let p = Point::new(3.0, 4.0);
    let ts = TranslateScale::new(Vec2::new(5.0, 6.0), 2.0);

    let Ok(()) = assert_near(p, (ts * ts.inverse()) * p);
    let Ok(()) = assert_near(p, (ts.inverse() * ts) * p);
  }
}
