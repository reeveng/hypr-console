//! A 2D size.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

#[cfg(feature = "schemars")]
use alloc::string::String;
use core::fmt;
use core::ops::{Add, AddAssign, Deref, DerefMut, Div, DivAssign, Mul, MulAssign, Sub, SubAssign};

use crate::common::FloatExt;
use crate::{Axis, Rect, RoundedRect, RoundedRectRadii, Vec2};

#[cfg(not(feature = "std"))]
use crate::common::FloatFuncs;

#[repr(transparent)]
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(from = "SizeFields", into = "SizeFields"))]
pub struct Size(console_core_geometry::Size<f64>);

impl Deref for Size {
    type Target = console_core_geometry::Size<f64>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Size {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl From<console_core_geometry::Size<f64>> for Size {
    fn from(size: console_core_geometry::Size<f64>) -> Self {
        Self(size)
    }
}

impl From<Size> for console_core_geometry::Size<f64> {
    fn from(size: Size) -> Self {
        size.0
    }
}

#[cfg(any(feature = "serde", feature = "schemars"))]
#[cfg_attr(
    feature = "schemars",
    derive(schemars::JsonSchema),
    schemars(rename = "Size")
)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename = "Size")
)]
struct SizeFields {
    width: f64,
    height: f64,
}

#[cfg(feature = "serde")]
impl From<SizeFields> for Size {
    fn from(fields: SizeFields) -> Self {
        Self::new(fields.width, fields.height)
    }
}

#[cfg(feature = "serde")]
impl From<Size> for SizeFields {
    fn from(size: Size) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

#[cfg(feature = "schemars")]
impl schemars::JsonSchema for Size {
    fn schema_name() -> String {
        SizeFields::schema_name()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        SizeFields::json_schema(generator)
    }
}

impl Size {
    pub const ZERO: Size = Size::new(0., 0.);

    pub const INFINITY: Size = Size::new(f64::INFINITY, f64::INFINITY);

    #[inline(always)]
    #[must_use]
    pub const fn new(width: f64, height: f64) -> Self {
        Self(console_core_geometry::Size { width, height })
    }

    #[must_use]
    pub const fn max_side(self) -> f64 {
        let Ok(answer) = self.0.max_side();
        answer
    }

    #[must_use]
    pub const fn min_side(self) -> f64 {
        let Ok(answer) = self.0.min_side();
        answer
    }

    #[inline]
    #[must_use]
    pub const fn area(self) -> f64 {
        let Ok(answer) = self.0.area();
        answer
    }

    #[doc(alias = "is_empty")]
    #[inline]
    #[must_use]
    pub const fn is_zero_area(self) -> bool {
        ::core::matches!(::core::primitive::f64::classify(self.area()), ::core::num::FpCategory::Zero)
    }

    #[must_use]
    pub const fn min(self, other: Size) -> Self {
        Self::new(
            self.0.width.min(other.0.width),
            self.0.height.min(other.0.height),
        )
    }

    #[must_use]
    pub const fn max(self, other: Size) -> Self {
        Self::new(
            self.0.width.max(other.0.width),
            self.0.height.max(other.0.height),
        )
    }

    #[must_use]
    pub const fn clamp(self, min: Size, max: Size) -> Self {
        self.max(min).min(max)
    }

    #[inline(always)]
    #[must_use]
    pub const fn to_vec2(self) -> Vec2 {
        Vec2::new(self.0.width, self.0.height)
    }

    #[inline]
    #[must_use]
    pub fn round(self) -> Size {
        Size::new(self.0.width.round(), self.0.height.round())
    }

    #[inline]
    #[must_use]
    pub fn ceil(self) -> Size {
        Size::new(self.0.width.ceil(), self.0.height.ceil())
    }

    #[inline]
    #[must_use]
    pub fn floor(self) -> Size {
        Size::new(self.0.width.floor(), self.0.height.floor())
    }

    #[inline]
    #[must_use]
    pub fn expand(self) -> Size {
        Size::new(self.0.width.expand(), self.0.height.expand())
    }

    #[inline]
    #[must_use]
    pub fn trunc(self) -> Size {
        Size::new(self.0.width.trunc(), self.0.height.trunc())
    }

    #[inline]
    #[must_use]
    pub const fn aspect_ratio_width(self) -> f64 {



        self.0.width / self.0.height
    }

    #[deprecated(
        note = "You should use `aspect_ratio_width` instead, as this method returns a potentially unexpected value.",
        since = "0.12.0"
    )]
    #[inline]


    #[must_use]
    pub const fn aspect_ratio(self) -> f64 {
        self.0.height / self.0.width
    }

    #[inline(always)]
    #[must_use]
    pub const fn to_rect(self) -> Rect {
        Rect::new(0., 0., self.0.width, self.0.height)
    }

    #[inline]
    #[must_use]
    pub fn to_rounded_rect(self, radii: impl Into<RoundedRectRadii>) -> RoundedRect {
        self.to_rect().to_rounded_rect(radii)
    }

    #[inline]
    #[must_use]
    pub const fn is_finite(self) -> bool {
        self.0.width.is_finite() && self.0.height.is_finite()
    }

    #[inline]
    #[must_use]
    pub const fn is_nan(self) -> bool {
        self.0.width.is_nan() || self.0.height.is_nan()
    }

    #[inline]
    #[must_use]
    pub const fn get_coord(self, axis: Axis) -> f64 {
        match axis {
            Axis::Horizontal => self.0.width,
            Axis::Vertical => self.0.height,
        }
    }

    #[inline]
    pub const fn get_coord_mut(&mut self, axis: Axis) -> &mut f64 {
        match axis {
            Axis::Horizontal => &mut self.0.width,
            Axis::Vertical => &mut self.0.height,
        }
    }

    #[inline]
    pub const fn set_coord(&mut self, axis: Axis, value: f64) {
        match axis {
            Axis::Horizontal => self.0.width = value,
            Axis::Vertical => self.0.height = value,
        }
    }
}

impl fmt::Debug for Size {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}W×{:?}H", self.width, self.height)
    }
}

impl fmt::Display for Size {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "(")?;
        fmt::Display::fmt(&self.width, formatter)?;
        write!(formatter, "×")?;
        fmt::Display::fmt(&self.height, formatter)?;
        write!(formatter, ")")
    }
}

impl MulAssign<f64> for Size {
    #[inline]
    fn mul_assign(&mut self, other: f64) {
        *self = *self * other;
    }
}

impl Mul<Size> for f64 {
    type Output = Size;

    #[inline]
    fn mul(self, other: Size) -> Size {
        other * self
    }
}

impl Mul<f64> for Size {
    type Output = Size;

    #[inline]
    fn mul(self, other: f64) -> Size {
        Self::new(self.width * other, self.height * other)
    }
}

impl DivAssign<f64> for Size {
    #[inline]
    fn div_assign(&mut self, other: f64) {
        *self = *self / other;
    }
}

impl Div<f64> for Size {
    type Output = Size;

    #[inline]
    fn div(self, other: f64) -> Size {
        Self::new(self.width / other, self.height / other)
    }
}

impl Add<Size> for Size {
    type Output = Size;

    #[inline]
    fn add(self, other: Size) -> Size {
        Self::new(self.width + other.width, self.height + other.height)
    }
}

impl AddAssign<Size> for Size {
    #[inline]
    fn add_assign(&mut self, other: Size) {
        *self = *self + other;
    }
}

impl Sub<Size> for Size {
    type Output = Size;

    #[inline]
    fn sub(self, other: Size) -> Size {
        Self::new(self.width - other.width, self.height - other.height)
    }
}

impl SubAssign<Size> for Size {
    #[inline]
    fn sub_assign(&mut self, other: Size) {
        *self = *self - other;
    }
}

impl From<(f64, f64)> for Size {
    #[inline(always)]
    fn from(v: (f64, f64)) -> Size {
        Self::new(v.0, v.1)
    }
}

impl From<Size> for (f64, f64) {
    #[inline(always)]
    fn from(v: Size) -> (f64, f64) {
        (v.width, v.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_dimensions_can_be_read_and_changed_through_a_curve_size() {
        let original = console_core_geometry::Size {
            width: 3.0,
            height: 5.0,
        };
        let mut size = Size::from(original);
        size.width = 7.0;

        assert_eq!(size.to_rect(), Rect::new(0.0, 0.0, 7.0, 5.0));
        assert_eq!(
            console_core_geometry::Size::from(size),
            console_core_geometry::Size {
                width: 7.0,
                height: 5.0
            }
        );
    }

    #[test]
    fn display() {
        let s = Size::new(-0.12345, 9.87654);
        assert_eq!(format!("{s}"), "(-0.12345×9.87654)");

        let s = Size::new(-0.12345, 9.87654);
        assert_eq!(format!("{s:+6.2}"), "( -0.12× +9.88)");
    }

    #[test]
    #[expect(deprecated, reason = "Testing deprecated function.")]
    fn aspect_ratio() {
        let s = Size::new(1.0, 1.0);
        assert!((s.aspect_ratio() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn aspect_ratio_width() {
        let s = Size::new(1.0, 1.0);
        assert!((s.aspect_ratio_width() - 1.0).abs() < 1e-6);


        let s = Size::new(36.0, 24.0);
        assert!((s.aspect_ratio_width() - 1.5).abs() < 1e-6);

        let s = Size::new(3840.0, 2160.0);
        assert!((s.aspect_ratio_width() - (16. / 9.)).abs() < 1e-6);
    }
}
