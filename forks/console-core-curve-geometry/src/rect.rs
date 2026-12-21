//! A rectangle.
//!
//! Copyright 2019 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use console_core_geometry::{Bounds, Containment};
use core::fmt;
use core::ops::{Add, Sub};

use crate::{
    Axis, Ellipse, Insets, PathEl, Point, RoundedRect, RoundedRectRadii, Shape, Size, Vec2,
};

#[cfg(not(feature = "std"))]
use crate::common::FloatFuncs;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl From<Bounds<f64>> for Rect {
    fn from(bounds: Bounds<f64>) -> Self {
        Self::from_bounds(bounds)
    }
}

impl From<Rect> for Bounds<f64> {
    fn from(rectangle: Rect) -> Self {
        rectangle.bounds()
    }
}

impl Rect {
    pub const ZERO: Rect = Rect::new(0., 0., 0., 0.);

    #[inline(always)]
    #[must_use]
    pub const fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        Self { x0, y0, x1, y1 }
    }

    #[must_use]
    pub const fn from_bounds(bounds: Bounds<f64>) -> Self {
        let Bounds { x0, y0, x1, y1 } = bounds;
        Self::new(x0, y0, x1, y1)
    }

    #[must_use]
    pub const fn bounds(&self) -> Bounds<f64> {
        Bounds {
            x0: self.x0,
            y0: self.y0,
            x1: self.x1,
            y1: self.y1,
        }
    }

    #[inline]
    #[must_use]
    pub fn from_points(p0: impl Into<Point>, p1: impl Into<Point>) -> Rect {
        let Ok(bounds) = Bounds::<f64>::from_points(<::console_core_geometry::Point<::core::primitive::f64> as ::core::convert::From<crate::point::Point>>::from(<_ as ::core::convert::Into<crate::point::Point>>::into(p0)), <::console_core_geometry::Point<::core::primitive::f64> as ::core::convert::From<crate::point::Point>>::from(<_ as ::core::convert::Into<crate::point::Point>>::into(p1)));
        Self::from_bounds(bounds)
    }

    #[inline]
    #[must_use]
    pub fn from_origin_size(origin: impl Into<Point>, size: impl Into<Size>) -> Rect {
        let origin_2 = <_ as ::core::convert::Into<crate::point::Point>>::into(origin);
        Rect::from_points(origin_2, origin_2 + <_ as ::core::convert::Into<crate::size::Size>>::into(size).to_vec2())
    }

    #[inline]
    #[must_use]
    pub fn from_center_size(center: impl Into<Point>, size: impl Into<Size>) -> Rect {
        let center_2 = <_ as ::core::convert::Into<crate::point::Point>>::into(center);
        let size_2 = 0.5 * <_ as ::core::convert::Into<crate::size::Size>>::into(size);
        Rect::new(
            center_2.x - size_2.width,
            center_2.y - size_2.height,
            center_2.x + size_2.width,
            center_2.y + size_2.height,
        )
    }

    #[inline]
    #[must_use]
    pub fn with_origin(self, origin: impl Into<Point>) -> Rect {
        Rect::from_origin_size(origin, self.size())
    }

    #[inline]
    #[must_use]
    pub fn with_size(self, size: impl Into<Size>) -> Rect {
        Rect::from_origin_size(self.origin(), size)
    }

    #[inline]
    #[must_use]
    pub fn inset(self, insets: impl Into<Insets>) -> Rect {
        self + <_ as ::core::convert::Into<crate::insets::Insets>>::into(insets)
    }

    #[inline]
    #[must_use]
    pub const fn width(&self) -> f64 {
        let Ok(width) = self.bounds().width();
        width
    }

    #[inline]
    #[must_use]
    pub const fn height(&self) -> f64 {
        let Ok(height) = self.bounds().height();
        height
    }

    #[inline]
    #[must_use]
    pub const fn min_x(&self) -> f64 {
        self.x0.min(self.x1)
    }

    #[inline]
    #[must_use]
    pub const fn max_x(&self) -> f64 {
        self.x0.max(self.x1)
    }

    #[inline]
    #[must_use]
    pub const fn min_y(&self) -> f64 {
        self.y0.min(self.y1)
    }

    #[inline]
    #[must_use]
    pub const fn max_y(&self) -> f64 {
        self.y0.max(self.y1)
    }

    #[inline(always)]
    #[must_use]
    pub const fn origin(&self) -> Point {
        Point::new(self.x0, self.y0)
    }

    #[inline]
    #[must_use]
    pub const fn size(&self) -> Size {
        let Ok(size) = self.bounds().size();
        Size::new(size.width, size.height)
    }

    #[inline]
    #[must_use]
    pub const fn area(&self) -> f64 {
        self.width() * self.height()
    }

    #[doc(alias = "is_empty")]
    #[inline]
    #[must_use]
    pub const fn is_zero_area(&self) -> bool {
        ::core::matches!(::core::primitive::f64::classify(self.area()), ::core::num::FpCategory::Zero)
    }

    #[inline]
    #[must_use]
    pub const fn center(&self) -> Point {
        Point::new(0.5 * (self.x0 + self.x1), 0.5 * (self.y0 + self.y1))
    }

    #[inline]
    #[must_use]
    pub fn contains(&self, point: impl Into<Point>) -> bool {
        let Ok(containment) = self.bounds().contains(<::console_core_geometry::Point<::core::primitive::f64> as ::core::convert::From<crate::point::Point>>::from(<_ as ::core::convert::Into<crate::point::Point>>::into(point)));

        matches!(containment, Containment::Inside)
    }

    #[inline]
    #[must_use]
    pub const fn abs(&self) -> Rect {
        let Ok(bounds) = self.bounds().normalized();
        Self::from_bounds(bounds)
    }

    #[inline]
    #[must_use]
    pub const fn union(&self, other: Rect) -> Rect {
        let Ok(bounds) = self.bounds().union(other.bounds());
        Self::from_bounds(bounds)
    }

    #[must_use]
    pub fn union_pt(&self, pt: impl Into<Point>) -> Rect {
        let pt_2 = <_ as ::core::convert::Into<crate::point::Point>>::into(pt);
        Rect::new(
            self.x0.min(pt_2.x),
            self.y0.min(pt_2.y),
            self.x1.max(pt_2.x),
            self.y1.max(pt_2.y),
        )
    }

    #[inline]
    #[must_use]
    pub const fn intersect(&self, other: Rect) -> Rect {
        let Ok(bounds) = self.bounds().intersect(other.bounds());
        Self::from_bounds(bounds)
    }

    #[inline]
    #[must_use]
    pub const fn overlaps(&self, other: Rect) -> bool {
        self.x0 <= other.x1 && self.x1 >= other.x0 && self.y0 <= other.y1 && self.y1 >= other.y0
    }

    #[inline]
    #[must_use]
    pub const fn contains_rect(&self, other: Rect) -> bool {
        self.x0 <= other.x0 && self.y0 <= other.y0 && self.x1 >= other.x1 && self.y1 >= other.y1
    }

    #[must_use]
    pub const fn inflate(&self, width: f64, height: f64) -> Rect {
        Rect::new(
            self.x0 - width,
            self.y0 - height,
            self.x1 + width,
            self.y1 + height,
        )
    }

    #[inline]
    #[must_use]
    pub fn round(self) -> Rect {
        Rect::new(
            self.x0.round(),
            self.y0.round(),
            self.x1.round(),
            self.y1.round(),
        )
    }

    #[inline]
    #[must_use]
    pub fn ceil(self) -> Rect {
        Rect::new(
            self.x0.ceil(),
            self.y0.ceil(),
            self.x1.ceil(),
            self.y1.ceil(),
        )
    }

    #[inline]
    #[must_use]
    pub fn floor(self) -> Rect {
        Rect::new(
            self.x0.floor(),
            self.y0.floor(),
            self.x1.floor(),
            self.y1.floor(),
        )
    }

    #[inline]
    #[must_use]
    pub fn expand(self) -> Rect {

        let (x0, x1) = if self.x0 < self.x1 {
            (self.x0.floor(), self.x1.ceil())
        } else {
            (self.x0.ceil(), self.x1.floor())
        };
        let (y0, y1) = if self.y0 < self.y1 {
            (self.y0.floor(), self.y1.ceil())
        } else {
            (self.y0.ceil(), self.y1.floor())
        };
        Rect::new(x0, y0, x1, y1)
    }

    #[inline]
    #[must_use]
    pub fn trunc(self) -> Rect {

        let (x0, x1) = if self.x0 < self.x1 {
            (self.x0.ceil(), self.x1.floor())
        } else {
            (self.x0.floor(), self.x1.ceil())
        };
        let (y0, y1) = if self.y0 < self.y1 {
            (self.y0.ceil(), self.y1.floor())
        } else {
            (self.y0.floor(), self.y1.ceil())
        };
        Rect::new(x0, y0, x1, y1)
    }

    #[inline]
    #[must_use]
    pub const fn scale_from_origin(self, factor: f64) -> Rect {
        Rect::new(
            self.x0 * factor,
            self.y0 * factor,
            self.x1 * factor,
            self.y1 * factor,
        )
    }

    #[inline]
    #[must_use]
    pub fn to_rounded_rect(self, radii: impl Into<RoundedRectRadii>) -> RoundedRect {
        RoundedRect::from_rect(self, radii)
    }

    #[inline]
    #[must_use]
    pub fn to_ellipse(self) -> Ellipse {
        Ellipse::from_rect(self)
    }

    #[inline]
    #[must_use]
    pub const fn aspect_ratio_width(self) -> f64 {
        self.size().aspect_ratio_width()
    }

    #[deprecated(
        note = "You should use `aspect_ratio_width` instead, as this method returns a potentially unexpected value.",
        since = "0.12.0"
    )]
    #[inline]
    #[must_use]
    pub fn aspect_ratio(&self) -> f64 {
        #[expect(deprecated, reason = "This method is deprecated for the same reason.")]
        self.size().aspect_ratio()
    }

    #[must_use]
    pub const fn inscribed_rect_with_aspect_ratio(&self, aspect_ratio: f64) -> Rect {
        let self_size = self.size();
        let (width, height) = (self.width(), self.height());
        let self_aspect = self_size.aspect_ratio_width();




        if self_aspect.is_nan() || (self_aspect - aspect_ratio).abs() < 1e-9 {

            *self
        } else if self_aspect.abs() < aspect_ratio.abs() {



            let new_height = width * aspect_ratio.recip();
            let gap = (height - new_height) * 0.5;
            let y0 = self.y0 + gap;
            let y1 = self.y1 - gap;
            Rect::new(self.x0, y0, self.x1, y1)
        } else {

            let new_width = height * aspect_ratio;
            let gap = (width - new_width) * 0.5;
            let x0 = self.x0 + gap;
            let x1 = self.x1 - gap;
            Rect::new(x0, self.y0, x1, self.y1)
        }
    }

    #[deprecated(
        note = "You should use `inscribed_rect_with_aspect_ratio` instead, as this method expects an unusually defined parameter.",
        since = "0.12.0"
    )]
    #[must_use]
    pub fn contained_rect_with_aspect_ratio(&self, inverse_aspect_ratio: f64) -> Rect {
        self.inscribed_rect_with_aspect_ratio(1. / inverse_aspect_ratio)
    }

    #[inline]
    #[must_use]
    pub const fn is_finite(&self) -> bool {
        self.x0.is_finite() && self.x1.is_finite() && self.y0.is_finite() && self.y1.is_finite()
    }

    #[inline]
    #[must_use]
    pub const fn is_nan(&self) -> bool {
        self.x0.is_nan() || self.y0.is_nan() || self.x1.is_nan() || self.y1.is_nan()
    }

    #[inline]
    #[must_use]
    pub const fn get_coords(self, axis: Axis) -> (f64, f64) {
        match axis {
            Axis::Horizontal => (self.x0, self.x1),
            Axis::Vertical => (self.y0, self.y1),
        }
    }

    #[inline]
    pub const fn get_coords_mut(&mut self, axis: Axis) -> (&mut f64, &mut f64) {
        match axis {
            Axis::Horizontal => (&mut self.x0, &mut self.x1),
            Axis::Vertical => (&mut self.y0, &mut self.y1),
        }
    }

    #[inline]
    pub const fn set_coords(&mut self, axis: Axis, v0: f64, v1: f64) {
        match axis {
            Axis::Horizontal => (self.x0, self.x1) = (v0, v1),
            Axis::Vertical => (self.y0, self.y1) = (v0, v1),
        }
    }
}

impl From<(Point, Point)> for Rect {
    #[inline(always)]
    fn from(points: (Point, Point)) -> Rect {
        Rect::from_points(points.0, points.1)
    }
}

impl From<(Point, Size)> for Rect {
    fn from(params: (Point, Size)) -> Rect {
        Rect::from_origin_size(params.0, params.1)
    }
}

impl Add<Vec2> for Rect {
    type Output = Rect;

    #[inline]
    fn add(self, v: Vec2) -> Rect {
        Rect::new(self.x0 + v.x, self.y0 + v.y, self.x1 + v.x, self.y1 + v.y)
    }
}

impl Sub<Vec2> for Rect {
    type Output = Rect;

    #[inline]
    fn sub(self, v: Vec2) -> Rect {
        Rect::new(self.x0 - v.x, self.y0 - v.y, self.x1 - v.x, self.y1 - v.y)
    }
}

impl Sub for Rect {
    type Output = Insets;

    #[inline]
    fn sub(self, other: Rect) -> Insets {
        let Ok(edges) = self.bounds().expansion_from(other.bounds());
        Insets::from(edges)
    }
}

#[doc(hidden)]
pub struct RectPathIter {
    rect: Rect,
    ix: usize,
}

impl Shape for Rect {
    type PathElementsIter<'iter> = RectPathIter;

    fn path_elements(&self, _tolerance: f64) -> RectPathIter {
        RectPathIter { rect: *self, ix: 0 }
    }



    #[inline]
    fn area(&self) -> f64 {
        Rect::area(self)
    }

    #[inline]
    fn perimeter(&self, _accuracy: f64) -> f64 {
        2.0 * (self.width().abs() + self.height().abs())
    }

    #[inline]
    fn winding(&self, pt: Point) -> i32 {
        let xmin = self.x0.min(self.x1);
        let xmax = self.x0.max(self.x1);
        let ymin = self.y0.min(self.y1);
        let ymax = self.y0.max(self.y1);

        if pt.x >= xmin && pt.x < xmax && pt.y >= ymin && pt.y < ymax {
            if (self.x1 > self.x0) ^ (self.y1 > self.y0) {
                -1
            } else {
                1
            }
        } else {
            0
        }
    }

    #[inline]
    fn bounding_box(&self) -> Rect {
        self.abs()
    }

    #[inline(always)]
    fn as_rect(&self) -> Option<Rect> {
        Some(*self)
    }

    #[inline]
    fn contains(&self, pt: Point) -> bool {
        self.contains(pt)
    }
}


impl Iterator for RectPathIter {
    type Item = PathEl;

    fn next(&mut self) -> Option<PathEl> {
        match (1, &mut self.ix) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        match self.ix {
            1 => Some(PathEl::MoveTo(Point::new(self.rect.x0, self.rect.y0))),
            2 => Some(PathEl::LineTo(Point::new(self.rect.x1, self.rect.y0))),
            3 => Some(PathEl::LineTo(Point::new(self.rect.x1, self.rect.y1))),
            4 => Some(PathEl::LineTo(Point::new(self.rect.x0, self.rect.y1))),
            5 => Some(PathEl::ClosePath),
            _ => None,
        }
    }
}

impl fmt::Debug for Rect {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if f.alternate() {
            write!(
                f,
                "Rect {{ origin: {:?}, size: {:?} }}",
                self.origin(),
                self.size()
            )
        } else {
            write!(
                f,
                "Rect {{ x0: {:?}, y0: {:?}, x1: {:?}, y1: {:?} }}",
                self.x0, self.y0, self.x1, self.y1
            )
        }
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Rect {{ ")?;
        fmt::Display::fmt(&self.origin(), f)?;
        write!(f, " ")?;
        fmt::Display::fmt(&self.size(), f)?;
        write!(f, " }}")
    }
}

#[cfg(test)]
mod tests {
    use crate::{Point, Rect, Shape};
    use console_core_geometry::Bounds;

    #[test]
    fn curve_rectangles_expose_the_shared_bounds() {
        const BOUNDS: Bounds<f64> = Bounds {
            x0: 1.0,
            y0: 2.0,
            x1: 6.0,
            y1: 8.0,
        };
        const RECTANGLE: Rect = Rect::from_bounds(BOUNDS);
        const WIDTH: f64 = RECTANGLE.width();

        let mut rectangle = RECTANGLE;
        assert_eq!(WIDTH, 5.0);
        assert_eq!(rectangle.bounds(), BOUNDS);
        core::mem::swap(&mut rectangle.x0, &mut rectangle.x1);
        let bounds = Bounds::<f64>::from(rectangle);
        assert_eq!((bounds.x0, bounds.x1), (6.0, 1.0));
    }

    fn assert_approx_eq(x: f64, y: f64) {
        assert!((x - y).abs() < 1e-7);
    }

    #[test]
    fn area_sign() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let center = r.center();
        assert_approx_eq(r.area(), 100.0);

        assert_eq!(r.winding(center), 1);

        let p = r.to_path(1e-9);
        assert_approx_eq(r.area(), p.area());
        assert_eq!(r.winding(center), p.winding(center));

        let r_flip = Rect::new(0.0, 10.0, 10.0, 0.0);
        assert_approx_eq(r_flip.area(), -100.0);

        assert_eq!(r_flip.winding(Point::new(5.0, 5.0)), -1);
        let p_flip = r_flip.to_path(1e-9);
        assert_approx_eq(r_flip.area(), p_flip.area());
        assert_eq!(r_flip.winding(center), p_flip.winding(center));
    }

    #[test]
    fn display() {
        let r = Rect::from_origin_size((10., 12.23214), (22.222222222, 23.1));
        assert_eq!(
            format!("{r}"),
            "Rect { (10, 12.23214) (22.222222222×23.1) }"
        );
        assert_eq!(format!("{r:.2}"), "Rect { (10.00, 12.23) (22.22×23.10) }");
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Testing behaviour of deprecated function is still as expected."
    )]
    fn contained_rect_with_aspect_ratio() {
        #[track_caller]
        fn case(outer: [f64; 4], aspect_ratio: f64, expected: [f64; 4]) {
            let outer = Rect::new(outer[0], outer[1], outer[2], outer[3]);
            let expected = Rect::new(expected[0], expected[1], expected[2], expected[3]);
            assert_eq!(
                outer.contained_rect_with_aspect_ratio(aspect_ratio),
                expected
            );
            assert!(
                expected.size().width.abs() <= outer.size().width.abs()
                    && expected.size().width.abs() <= outer.size().height.abs(),
                "Sanity check {expected} should be smaller than {outer}."
            );
        }

        case([0.0, 0.0, 10.0, 20.0], 1.0, [0.0, 5.0, 10.0, 15.0]);
        case([0.0, 20.0, 10.0, 0.0], 1.0, [0.0, 5.0, 10.0, 15.0]);
        case([10.0, 0.0, 0.0, 20.0], 1.0, [10.0, 15.0, 0.0, 5.0]);
        case([10.0, 20.0, 0.0, 0.0], 1.0, [10.0, 15.0, 0.0, 5.0]);

        case([0.0, 0.0, 10.0, 20.0], 0.5, [0.0, 7.5, 10.0, 12.5]);

        case([0.0, 0.0, 10.0, 20.0], 2.0, [0.0, 0.0, 10.0, 20.0]);

        case([0.0, 0.0, 10.0, 20.0], -1.0, [0.0, 15.0, 10.0, 5.0]);

        case([0.0, 0.0, 10.0, 20.0], f64::INFINITY, [5.0, 0.0, 5.0, 20.0]);

        case([0.0, 0.0, 10.0, 20.0], 0.0, [0.0, 10.0, 10.0, 10.0]);

        case([0.0, 0.0, 0.0, 20.0], 1.0, [0.0, 10.0, 0.0, 10.0]);

        case([0.0, 0.0, 0.0, 20.0], 0.0, [0.0, 10.0, 0.0, 10.0]);

        case([0.0, 0.0, 0.0, 0.0], 0.0, [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn inscribed_rect_with_aspect_ratio() {
        #[track_caller]
        fn case(outer: [f64; 4], aspect_ratio: f64, expected: [f64; 4]) {
            let outer = Rect::new(outer[0], outer[1], outer[2], outer[3]);
            let expected = Rect::new(expected[0], expected[1], expected[2], expected[3]);
            assert_eq!(
                outer.inscribed_rect_with_aspect_ratio(aspect_ratio),
                expected
            );
            assert!(
                expected.size().width.abs() <= outer.size().width.abs()
                    && expected.size().width.abs() <= outer.size().height.abs(),
                "Sanity check {expected} should be smaller than {outer}."
            );
        }

        case([0.0, 0.0, 10.0, 20.0], 1.0, [0.0, 5.0, 10.0, 15.0]);
        case([0.0, 20.0, 10.0, 0.0], 1.0, [0.0, 5.0, 10.0, 15.0]);
        case([10.0, 0.0, 0.0, 20.0], 1.0, [10.0, 15.0, 0.0, 5.0]);
        case([10.0, 20.0, 0.0, 0.0], 1.0, [10.0, 15.0, 0.0, 5.0]);

        case([0.0, 0.0, 10.0, 20.0], 0.5, [0.0, 0.0, 10.0, 20.0]);

        case([0.0, 0.0, 10.0, 20.0], 2.0, [0.0, 7.5, 10.0, 12.5]);

        case([0.0, 0.0, 10.0, 20.0], -1.0, [0.0, 15.0, 10.0, 5.0]);

        case(
            [0.0, 0.0, 10.0, 20.0],
            f64::INFINITY,
            [0.0, 10.0, 10.0, 10.0],
        );

        case([0.0, 0.0, 10.0, 20.0], 0.0, [5.0, 0.0, 5.0, 20.0]);

        case([0.0, 0.0, 0.0, 20.0], 1.0, [0.0, 10.0, 0.0, 10.0]);

        case([0.0, 0.0, 0.0, 20.0], 0.0, [0.0, 0.0, 0.0, 20.0]);

        case([0.0, 0.0, 20.0, 0.0], 0.0, [10.0, 0.0, 10.0, 0.0]);

        case([0.0, 0.0, 0.0, 0.0], 0.0, [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    #[expect(deprecated, reason = "Testing deprecated function.")]
    fn aspect_ratio() {
        let test = Rect::new(0.0, 0.0, 1.0, 1.0);
        assert!((test.aspect_ratio() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn aspect_ratio_width() {
        let test = Rect::new(0.0, 0.0, 1.0, 1.0);
        assert!((test.aspect_ratio_width() - 1.0).abs() < 1e-6);

        let test = Rect::new(0.0, 0.0, 16.0, 10.0);
        assert!((test.aspect_ratio_width() - 1.6).abs() < 1e-6);

        let test = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        assert!((test.aspect_ratio_width() - (16. / 9.)).abs() < 1e-6);
    }

    #[test]
    fn contained_rect_overlaps() {
        let outer = Rect::new(0.0, 0.0, 10.0, 10.0);
        let inner = Rect::new(2.0, 2.0, 4.0, 4.0);
        assert!(outer.overlaps(inner));
    }

    #[test]
    fn overlapping_rect_overlaps() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 15.0, 15.0);
        assert!(a.overlaps(b));
    }

    #[test]
    fn disjoint_rect_overlaps() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(11.0, 11.0, 15.0, 15.0);
        assert!(!a.overlaps(b));
    }

    #[test]
    fn sharing_edge_overlaps() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(10.0, 0.0, 20.0, 10.0);
        assert!(a.overlaps(b));
    }


    #[test]
    fn disjoint_rect_overlaps_negative() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(-10.0, -10.0, -5.0, -5.0);
        assert!(!a.overlaps(b));
    }

    #[test]
    fn contained_rectangle_contains() {
        let outer = Rect::new(0.0, 0.0, 10.0, 10.0);
        let inner = Rect::new(2.0, 2.0, 4.0, 4.0);
        assert!(outer.contains_rect(inner));
    }

    #[test]
    fn overlapping_rectangle_contains() {
        let outer = Rect::new(0.0, 0.0, 10.0, 10.0);
        let inner = Rect::new(5.0, 5.0, 15.0, 15.0);
        assert!(!outer.contains_rect(inner));
    }

    #[test]
    fn disjoint_rectangle_contains() {
        let outer = Rect::new(0.0, 0.0, 10.0, 10.0);
        let inner = Rect::new(11.0, 11.0, 15.0, 15.0);
        assert!(!outer.contains_rect(inner));
    }

    #[test]
    fn rect_intersect_zero() {

        let a = Rect::new(25., 101., 200., 130.);
        let b = Rect::new(0., 0., 100., 100.);

        for intersection in [a.intersect(b), b.intersect(a)] {
            assert_eq!(intersection.x0, 25.);
            assert_eq!(intersection.x1, 100.);
            assert_eq!(intersection.area(), 0.);
            assert_eq!(intersection.y0, intersection.y1);



            assert!([0., 100., 101., 130.].contains(&intersection.y0));
        }
    }
}
