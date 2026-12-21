//! Copyright 2025 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Point, Size, Vec2};

#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    #[inline]
    #[must_use]
    pub const fn cross(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }

    #[inline]
    #[must_use]
    pub const fn pack_point(self, axis_value: f64, cross_value: f64) -> Point {
        match self {
            Self::Horizontal => Point::new(axis_value, cross_value),
            Self::Vertical => Point::new(cross_value, axis_value),
        }
    }

    #[inline]
    #[must_use]
    pub const fn pack_size(self, axis_value: f64, cross_value: f64) -> Size {
        match self {
            Self::Horizontal => Size::new(axis_value, cross_value),
            Self::Vertical => Size::new(cross_value, axis_value),
        }
    }

    #[inline]
    #[must_use]
    pub const fn pack_vec2(self, axis_value: f64, cross_value: f64) -> Vec2 {
        match self {
            Self::Horizontal => Vec2::new(axis_value, cross_value),
            Self::Vertical => Vec2::new(cross_value, axis_value),
        }
    }

    #[inline]
    #[must_use]
    pub const fn pack_xy(self, axis_value: f64, cross_value: f64) -> (f64, f64) {
        match self {
            Self::Horizontal => (axis_value, cross_value),
            Self::Vertical => (cross_value, axis_value),
        }
    }
}
