//! Points, displacements, shapes, and affine transforms.
//!
//! A [`Point`] carries `x` and `y` in the caller's units, such as logical or
//! device pixels. A [`Rectangle`] combines a point as its origin with a
//! [`Size`] measured in the same units. A [`Vector2`] carries a change in
//! position and [`Insets`]
//! carry one offset for each rectangle edge.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_geometry_circle::Circle;
pub use console_core_geometry_line::{Crossing, LineSegment, Projection};
pub use console_core_geometry_point::Point;
pub use console_core_geometry_rectangle::{
  Bounds, Containment, Coordinate, CropMinimum, Insets, PixelRegions, Rectangle, Side,
};
pub use console_core_geometry_size::Size;
pub use console_core_geometry_transform::AffineTransform;
pub use console_core_geometry_triangle::{Barycentric, Triangle, Weights, Winding};
pub use console_core_geometry_vector::Vector2;
