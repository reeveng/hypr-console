/*!
`tiny-skia` is a tiny [Skia](https://skia.org/) subset ported to Rust.

`tiny-skia` API is a bit unconventional.
It doesn't look like cairo, QPainter (Qt), HTML Canvas or even Skia itself.
Instead, `tiny-skia` provides a set of low-level drawing APIs
and a user should manage the world transform, clipping mask and style manually.

See the `examples/` directory for usage examples.
*/

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(feature = "simd", feature(portable_simd))]

#[cfg(not(any(feature = "std", feature = "no-std-float")))]
compile_error!("You have to activate either the `std` or the `no-std-float` feature.");

#[cfg(feature = "std")]
extern crate std;

extern crate alloc;

mod alpha_runs;
mod blend_mode;
mod blitter;
mod color;
mod edge;
mod edge_builder;
mod edge_clipper;
mod fixed_point;
mod geom;
mod line_clipper;
mod mask;
mod math;
mod nearest_pixmap;
pub use nearest_pixmap::over_premultiplied;
mod path64;
mod path_geometry;
mod pipeline;
mod pixmap;
mod scan;
mod shaders;
mod wide;

mod painter;

pub use blend_mode::BlendMode;
pub use color::{ALPHA_OPAQUE, ALPHA_TRANSPARENT, ALPHA_U8_OPAQUE, ALPHA_U8_TRANSPARENT};
pub use color::{Color, ColorSpace, ColorU8, PremultipliedColor, PremultipliedColorU8};
pub use mask::{Mask, MaskType};
pub use painter::{CoverageMode, FillRule, Paint};
pub use pipeline::PipelinePrecision;
pub use pixmap::{BYTES_PER_PIXEL, Pixmap, PixmapMut, PixmapRef};
pub use shaders::{FilterQuality, GradientStop, PixmapPaint, SpreadMode};
pub use shaders::{LinearGradient, Pattern, RadialGradient, Shader, SweepGradient};

pub use console_core_paths::{
  FloatRectangle, IntRect, IntSize, NonZeroRect, Point, ScaleFactors, Size, Transform,
};
pub use console_core_paths::{LineCap, LineJoin, Stroke, StrokeDash};
pub use console_core_paths::{Path, PathBuilder, PathSegment, PathSegmentsIter, PathStroker};

type LengthU32 = core::num::NonZeroU32;

mod answers;
pub use answers::*;

#[cfg(test)]
mod test_support;
