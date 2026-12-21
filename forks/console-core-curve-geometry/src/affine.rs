//! Affine transforms.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_geometry::AffineTransform;
use core::ops::{Mul, MulAssign};

use crate::{Point, Rect, Vec2};

#[cfg(not(feature = "std"))]
use crate::common::FloatFuncs;

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct Affine(#[cfg_attr(feature = "schemars", schemars(with = "[f64; 6]"))] AffineTransform);

impl Affine {
    pub const IDENTITY: Affine = Affine::scale(1.0);

    pub const FLIP_Y: Affine = Affine::new([1.0, 0., 0., -1.0, 0., 0.]);

    pub const FLIP_X: Affine = Affine::new([-1.0, 0., 0., 1.0, 0., 0.]);

    #[inline(always)]
    #[must_use]
    pub const fn new(c: [f64; 6]) -> Affine {
        let Ok(transform) = AffineTransform::from_coefficients(c);
        Self(transform)
    }

    #[inline(always)]
    #[must_use]
    pub const fn scale(s: f64) -> Affine {
        Self::scale_non_uniform(s, s)
    }

    #[inline(always)]
    #[must_use]
    pub const fn scale_non_uniform(s_x: f64, s_y: f64) -> Affine {
        let Ok(transform) = AffineTransform::scale(console_core_geometry::Size { width: s_x, height: s_y });
        Self(transform)
    }

    #[inline]
    #[must_use]
    pub fn scale_about(s: f64, center: impl Into<Point>) -> Affine {
        let center_2 = <_ as ::core::convert::Into<crate::point::Point>>::into(center).to_vec2();
        Self::translate(-center_2)
            .then_scale(s)
            .then_translate(center_2)
    }

    #[inline]
    #[must_use]
    pub fn rotate(th: f64) -> Affine {
        let (s, c) = th.sin_cos();
        Affine::new([c, s, -s, c, 0.0, 0.0])
    }

    #[inline]
    #[must_use]
    pub fn rotate_about(th: f64, center: impl Into<Point>) -> Affine {
        let center_2 = <_ as ::core::convert::Into<crate::point::Point>>::into(center).to_vec2();
        Self::translate(-center_2)
            .then_rotate(th)
            .then_translate(center_2)
    }

    #[inline(always)]
    #[must_use]
    pub fn translate<V: Into<Vec2>>(p: V) -> Affine {
        let p_2 = <_ as ::core::convert::Into<crate::vec2::Vec2>>::into(p);
        let Ok(transform) = AffineTransform::translate(console_core_geometry::Point { x: p_2.x, y: p_2.y });
        Self(transform)
    }

    #[inline(always)]
    #[must_use]
    pub const fn skew(skew_x: f64, skew_y: f64) -> Affine {
        Affine::new([1.0, skew_y, skew_x, 1.0, 0.0, 0.0])
    }

    #[inline]
    #[must_use]
    pub fn reflect(point: impl Into<Point>, direction: impl Into<Vec2>) -> Self {
        let point_2 = <_ as ::core::convert::Into<crate::point::Point>>::into(point);
        let direction_2 = <_ as ::core::convert::Into<crate::vec2::Vec2>>::into(direction);

        let n = Vec2 {
            x: direction_2.y,
            y: -direction_2.x,
        }
        .normalize();


        let x2 = n.x * n.x;
        let xy = n.x * n.y;
        let y2 = n.y * n.y;

        let aff = Affine::new([
            1. - 2. * x2,
            -2. * xy,
            -2. * xy,
            1. - 2. * y2,
            point_2.x,
            point_2.y,
        ]);
        aff.pre_translate(-point_2.to_vec2())
    }

    #[inline]
    #[must_use]
    pub fn pre_rotate(self, th: f64) -> Self {
        self * Affine::rotate(th)
    }

    #[inline]
    #[must_use]
    pub fn pre_rotate_about(self, th: f64, center: impl Into<Point>) -> Self {
        self * Affine::rotate_about(th, center)
    }

    #[inline]
    #[must_use]
    pub fn pre_scale(self, scale: f64) -> Self {
        self * Affine::scale(scale)
    }

    #[inline]
    #[must_use]
    pub fn pre_scale_non_uniform(self, scale_x: f64, scale_y: f64) -> Self {
        self * Affine::scale_non_uniform(scale_x, scale_y)
    }

    #[inline]
    #[must_use]
    pub fn pre_translate(self, trans: Vec2) -> Self {
        self * Affine::translate(trans)
    }

    #[inline]
    #[must_use]
    pub fn pre_skew(self, skew_x: f64, skew_y: f64) -> Self {
        self * Affine::skew(skew_x, skew_y)
    }

    #[inline]
    #[must_use]
    pub fn pre_reflect(self, point: impl Into<Point>, direction: impl Into<Vec2>) -> Self {
        self * Affine::reflect(point, direction)
    }

    #[inline]
    #[must_use]
    pub fn then_rotate(self, th: f64) -> Self {
        Affine::rotate(th) * self
    }

    #[inline]
    #[must_use]
    pub fn then_rotate_about(self, th: f64, center: impl Into<Point>) -> Self {
        Affine::rotate_about(th, center) * self
    }

    #[inline]
    #[must_use]
    pub fn then_scale(self, scale: f64) -> Self {
        Affine::scale(scale) * self
    }

    #[inline]
    #[must_use]
    pub fn then_scale_non_uniform(self, scale_x: f64, scale_y: f64) -> Self {
        Affine::scale_non_uniform(scale_x, scale_y) * self
    }

    #[inline]
    #[must_use]
    pub fn then_scale_about(self, scale: f64, center: impl Into<Point>) -> Self {
        Affine::scale_about(scale, center) * self
    }

    #[inline]
    #[must_use]
    pub fn then_skew(self, skew_x: f64, skew_y: f64) -> Self {
        Affine::skew(skew_x, skew_y) * self
    }

    #[inline]
    #[must_use]
    pub fn then_reflect(self, point: impl Into<Point>, direction: impl Into<Vec2>) -> Self {
        Affine::reflect(point, direction) * self
    }

    #[inline]
    #[must_use]
    pub const fn then_translate(self, trans: Vec2) -> Self {
        let [a, b, c, d, e, f] = self.as_coeffs();
        Self::new([a, b, c, d, e + trans.x, f + trans.y])
    }

    #[must_use]
    pub const fn map_unit_square(rect: Rect) -> Affine {
        let bounds = rect.bounds();
        Affine::new([rect.width(), 0., 0., rect.height(), bounds.x0, bounds.y0])
    }

    #[inline(always)]
    #[must_use]
    pub const fn as_coeffs(self) -> [f64; 6] {
        let Ok(coefficients) = self.0.coefficients();
        coefficients
    }

    #[inline]
    #[must_use]
    pub const fn determinant(self) -> f64 {
        let Ok(determinant) = self.0.determinant();
        determinant
    }

    #[inline]
    #[must_use]
    pub const fn nuclear_norm_squared(self) -> f64 {
        self.frobenius_norm_squared() + 2. * self.determinant().abs()
    }

    #[inline]
    #[must_use]
    pub const fn frobenius_norm_squared(self) -> f64 {
        let [a, b, c, d, _, _] = self.as_coeffs();
        a * a + b * b + c * c + d * d
    }

    #[inline]
    #[must_use]
    pub fn spectral_norm(self) -> f64 {




        self.svd().0.x
    }

    #[must_use]
    pub const fn inverse(self) -> Affine {
        let [a, b, c, d, e, f] = self.as_coeffs();
        let inv_det = self.determinant().recip();
        Affine::new([
            inv_det * d,
            -inv_det * b,
            -inv_det * c,
            inv_det * a,
            inv_det * (c * f - d * e),
            inv_det * (b * e - a * f),
        ])
    }

    #[must_use]
    pub fn transform_rect_bbox(self, rect: Rect) -> Rect {
        let p00 = self * Point::new(rect.x0, rect.y0);
        let p01 = self * Point::new(rect.x0, rect.y1);
        let p10 = self * Point::new(rect.x1, rect.y0);
        let p11 = self * Point::new(rect.x1, rect.y1);
        Rect::from_points(p00, p01).union(Rect::from_points(p10, p11))
    }

    #[inline]
    #[must_use]
    pub const fn is_finite(&self) -> bool {
        let [a, b, c, d, e, f] = self.as_coeffs();
        a.is_finite()
            && b.is_finite()
            && c.is_finite()
            && d.is_finite()
            && e.is_finite()
            && f.is_finite()
    }

    #[inline]
    #[must_use]
    pub const fn is_nan(&self) -> bool {
        let [a, b, c, d, e, f] = self.as_coeffs();
        a.is_nan()
            || b.is_nan()
            || c.is_nan()
            || d.is_nan()
            || e.is_nan()
            || f.is_nan()
    }

    #[inline(always)]
    #[must_use]
    pub(crate) fn svd(self) -> (Vec2, f64) {
        let [a, b, c, d, _, _] = self.as_coeffs();
        let a2 = a * a;
        let b2 = b * b;
        let c2 = c * c;
        let d2 = d * d;
        let ab = a * b;
        let cd = c * d;
        let angle = 0.5 * (2.0 * (ab + cd)).atan2(a2 - b2 + c2 - d2);


































        let s1 = ((a + d).powi(2) + (b - c).powi(2)).sqrt();
        let s2 = ((a - d).powi(2) + (b + c).powi(2)).sqrt();
        (
            Vec2 {
                x: 0.5 * (s1 + s2),
                y: 0.5 * (s1 - s2).abs(),
            },
            angle,
        )
    }

    #[inline(always)]
    #[must_use]
    pub const fn translation(self) -> Vec2 {
        let [_, _, _, _, x, y] = self.as_coeffs();
        Vec2 { x, y }
    }

    #[must_use]
    #[inline(always)]
    pub const fn with_translation(self, trans: Vec2) -> Affine {
        let [a, b, c, d, _, _] = self.as_coeffs();
        Self::new([a, b, c, d, trans.x, trans.y])
    }
}

impl Default for Affine {
    #[inline(always)]
    fn default() -> Affine {
        Affine::IDENTITY
    }
}

impl Mul<Point> for Affine {
    type Output = Point;

    #[inline]
    fn mul(self, other: Point) -> Point {
        let Ok(point) = self.0.apply(<::console_core_geometry::Point<::core::primitive::f64> as ::core::convert::From<crate::point::Point>>::from(other));
        Point::from(point)
    }
}

impl Mul for Affine {
    type Output = Affine;

    #[inline]
    fn mul(self, other: Affine) -> Affine {
        Self(self.0 * other.0)
    }
}

impl MulAssign for Affine {
    #[inline]
    fn mul_assign(&mut self, other: Affine) {
        *self = self.mul(other);
    }
}

impl Mul<Affine> for f64 {
    type Output = Affine;

    #[inline]
    fn mul(self, other: Affine) -> Affine {
        Affine::new(other.as_coeffs().map(|coefficient| self * coefficient))
    }
}


#[cfg(feature = "mint")]
impl From<Affine> for mint::ColumnMatrix2x3<f64> {
    #[inline(always)]
    fn from(transform: Affine) -> mint::ColumnMatrix2x3<f64> {
        let [a, b, c, d, e, f] = transform.as_coeffs();

        mint::ColumnMatrix2x3 {
            x: mint::Vector2 { x: a, y: b },
            y: mint::Vector2 { x: c, y: d },
            z: mint::Vector2 { x: e, y: f },
        }
    }
}

#[cfg(feature = "mint")]
impl From<mint::ColumnMatrix2x3<f64>> for Affine {
    #[inline(always)]
    fn from(m: mint::ColumnMatrix2x3<f64>) -> Affine {
        Affine::new([m.x.x, m.x.y, m.y.x, m.y.y, m.z.x, m.z.y])
    }
}

#[cfg(test)]
mod tests {
    use crate::{Affine, Point, Vec2};
    use std::f64::consts::PI;

    fn assert_near(p0: Point, p1: Point) {
        assert!((p1 - p0).hypot() < 1e-9, "{p0:?} != {p1:?}");
    }

    fn affine_assert_near(a0: Affine, a1: Affine) {
        for (first, second) in a0.as_coeffs().into_iter().zip(a1.as_coeffs()) {
            assert!((first - second).abs() < 1e-9, "{a0:?} != {a1:?}");
        }
    }

    #[test]
    fn affine_basic() {
        let p = Point::new(3.0, 4.0);

        assert_near(Affine::default() * p, p);
        assert_near(Affine::scale(2.0) * p, Point::new(6.0, 8.0));
        assert_near(Affine::rotate(0.0) * p, p);
        assert_near(Affine::rotate(PI / 2.0) * p, Point::new(-4.0, 3.0));
        assert_near(Affine::translate((5.0, 6.0)) * p, Point::new(8.0, 10.0));
        assert_near(Affine::skew(0.0, 0.0) * p, p);
        assert_near(Affine::skew(2.0, 4.0) * p, Point::new(11.0, 16.0));
    }

    #[test]
    fn affine_mul() {
        let a1 = Affine::new([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let a2 = Affine::new([0.1, 1.2, 2.3, 3.4, 4.5, 5.6]);

        let px = Point::new(1.0, 0.0);
        let py = Point::new(0.0, 1.0);
        let pxy = Point::new(1.0, 1.0);
        assert_near(a1 * (a2 * px), (a1 * a2) * px);
        assert_near(a1 * (a2 * py), (a1 * a2) * py);
        assert_near(a1 * (a2 * pxy), (a1 * a2) * pxy);
    }

    #[test]
    fn affine_inv() {
        let a = Affine::new([0.1, 1.2, 2.3, 3.4, 4.5, 5.6]);
        let a_inv = a.inverse();

        let px = Point::new(1.0, 0.0);
        let py = Point::new(0.0, 1.0);
        let pxy = Point::new(1.0, 1.0);
        assert_near(a * (a_inv * px), px);
        assert_near(a * (a_inv * py), py);
        assert_near(a * (a_inv * pxy), pxy);
        assert_near(a_inv * (a * px), px);
        assert_near(a_inv * (a * py), py);
        assert_near(a_inv * (a * pxy), pxy);
    }

    #[test]
    fn reflection() {
        affine_assert_near(
            Affine::reflect(Point::ZERO, (1., 0.)),
            Affine::new([1., 0., 0., -1., 0., 0.]),
        );
        affine_assert_near(
            Affine::reflect(Point::ZERO, (0., 1.)),
            Affine::new([-1., 0., 0., 1., 0., 0.]),
        );

        affine_assert_near(
            Affine::reflect(Point::ZERO, (1., 1.)),
            Affine::new([0., 1., 1., 0., 0., 0.]),
        );


        let point = Point::new(0., 0.);
        let vec = Vec2::new(1., 1.);
        let map = Affine::reflect(point, vec);
        assert_near(map * Point::new(0., 0.), Point::new(0., 0.));
        assert_near(map * Point::new(1., 1.), Point::new(1., 1.));
        assert_near(map * Point::new(1., 2.), Point::new(2., 1.));


        let point = Point::new(1., 0.);
        let vec = Vec2::new(1., 1.);
        let map = Affine::reflect(point, vec);
        assert_near(map * Point::new(1., 0.), Point::new(1., 0.));
        assert_near(map * Point::new(2., 1.), Point::new(2., 1.));
        assert_near(map * Point::new(2., 2.), Point::new(3., 1.));
    }

    #[test]
    fn svd() {
        let a = Affine::new([1., 2., 3., 4., 5., 6.]);
        let a_no_translate = a.with_translation(Vec2::ZERO);


        let (scale, rotation) = a.svd();
        let (scale_no_translate, rotation_no_translate) = a_no_translate.svd();
        assert_near(scale.to_point(), scale_no_translate.to_point());
        assert!((rotation - rotation_no_translate).abs() <= 1e-9);

        assert_near(
            scale.to_point(),
            Point::new(5.4649857042190427, 0.36596619062625782),
        );
        assert!((rotation - 0.95691013360780001).abs() <= 1e-9);


        let a = Affine::new([0., 0., 0., 0., 5., 6.]);
        assert_eq!(a.determinant(), 0.);
        let (scale, rotation) = a.svd();
        assert_eq!(scale, Vec2::new(0., 0.));
        assert_eq!(rotation, 0.);
    }

    #[test]
    fn svd_singular_values() {

        let mat = |a, b, c, d| Affine::new([a, b, c, d, 0., 0.]);

        let s = mat(1., 0., 0., 1.).svd().0;
        assert_near(s.to_point(), Point::new(1., 1.));

        let s = mat(1., 0., 0., -1.).svd().0;
        assert_near(s.to_point(), Point::new(1., 1.));

        let s = mat(1., 1., 1., 1.).svd().0;
        assert_near(s.to_point(), Point::new(2., 0.));

        let s = mat(1., 1., 1., 1.).svd().0;
        assert_near(s.to_point(), Point::new(2., 0.));

        let s = mat(0., 0., 1., 0.).svd().0;
        assert_near(s.to_point(), Point::new(1., 0.));


        let s = Affine::scale_non_uniform(4., 8.)
            .then_rotate_about(42_f64.to_radians(), (-2., 50.))
            .svd()
            .0;
        assert_near(s.to_point(), Point::new(8., 4.));


        let s = Affine::scale_non_uniform(-20., 3.).svd().0;
        assert_near(s.to_point(), Point::new(20., 3.));
        let s = Affine::scale_non_uniform(-20., -3.).svd().0;
        assert_near(s.to_point(), Point::new(20., 3.));
        let s = Affine::scale_non_uniform(20., -3.).svd().0;
        assert_near(s.to_point(), Point::new(20., 3.));



        let m = mat(10., 9., -2.5, 3.3333);
        let s = m.svd().0;
        let prod = s.x * s.y;
        let det = m.determinant().abs();
        assert!(
            (prod - det) < 1e-9,
            "The product of the singular values {s:?} ({prod}) should be equal to the absolute determinant {det}.",
        );
    }

    #[test]
    fn rotate_about_composition() {
        let theta = core::f64::consts::FRAC_PI_2;
        let center = Point::new(-1., 0.);
        let translation = Vec2::new(0., 1.);
        let probe = Point::ORIGIN;

        let rotate_about = Affine::rotate_about(theta, center);
        let translate = Affine::translate(translation);



        let rotate_then_translate = translate * rotate_about;
        let translate_then_rotate = rotate_about * translate;
        assert_near(rotate_then_translate * probe, Point::new(-1., 2.));
        assert_near(translate_then_rotate * probe, Point::new(-2., 1.));


        affine_assert_near(
            rotate_about.then_translate(translation),
            rotate_then_translate,
        );
        affine_assert_near(
            translate.then_rotate_about(theta, center),
            translate_then_rotate,
        );


        affine_assert_near(
            translate.pre_rotate_about(theta, center),
            rotate_then_translate,
        );
    }
}
