//! Contains a [`Transform`] object holding values of an affine transformation matrix.

use super::instance::ResolvedPaint;
use console_core_font_reading::{ReadError, types::Matrix};

#[doc = " A transformation matrix."]
pub type Transform = Matrix<f32>;

impl TryFrom<&ResolvedPaint<'_>> for Transform {
  type Error = ReadError;

  fn try_from(paint: &ResolvedPaint<'_>) -> Result<Self, Self::Error> {
    match paint {
      ResolvedPaint::Rotate {
        angle,
        around_center,
        ..
      } => {
        let radians = (angle * 180.0).to_radians();
        #[cfg(feature = "libm")]
        let (sin_v, cos_v) = (libm::sinf(radians), libm::cosf(radians));
        #[cfg(not(feature = "libm"))]
        let (sin_v, cos_v) = (radians.sin(), radians.cos());

        let mut out_transform = Transform {
          xx: cos_v,
          xy: -sin_v,
          yx: sin_v,
          yy: cos_v,
          ..Default::default()
        };

        #[must_use]
        fn scalar_dot_product(
          console_core_font_reading::types::Point { x: a, y: c }: console_core_font_reading::types::Point<f32>,
          console_core_font_reading::types::Point { x: b, y: d }: console_core_font_reading::types::Point<f32>,
        ) -> core::result::Result<f32, console_core_never::Never> {
          Ok(a * b + c * d)
        }

        match around_center {
          Some(center) => {
            out_transform.dx = {
              let Ok(explicit_value) = scalar_dot_product(
                console_core_font_reading::types::Point {
                  x: sin_v,
                  y: 1.0 - cos_v,
                },
                console_core_font_reading::types::Point {
                  x: center.y,
                  y: center.x,
                },
              );
              explicit_value
            };
            out_transform.dy = {
              let Ok(explicit_value) = scalar_dot_product(
                console_core_font_reading::types::Point {
                  x: -sin_v,
                  y: 1.0 - cos_v,
                },
                console_core_font_reading::types::Point {
                  x: center.x,
                  y: center.y,
                },
              );
              explicit_value
            };
          }
          None => {}
        }

        Ok(out_transform)
      }
      ResolvedPaint::Scale {
        scale_x,
        scale_y,
        around_center,
        paint: _,
      } => {
        let mut out_transform = Transform {
          xx: *scale_x,
          yy: *scale_y,
          ..Transform::default()
        };

        match around_center {
          Some(center) => {
            out_transform.dx = center.x - scale_x * center.x;
            out_transform.dy = center.y - scale_y * center.y;
          }
          None => {}
        }

        Ok(out_transform)
      }
      ResolvedPaint::Skew {
        x_skew_angle,
        y_skew_angle,
        around_center,
        paint: _,
      } => {
        let skew_x = (x_skew_angle * 180.0).to_radians();
        let skew_y = (y_skew_angle * 180.0).to_radians();
        #[cfg(feature = "libm")]
        let (tan_x, tan_y) = (libm::tanf(skew_x), libm::tanf(skew_y));
        #[cfg(not(feature = "libm"))]
        let (tan_x, tan_y) = (skew_x.tan(), skew_y.tan());

        let mut out_transform = Transform {
          xy: -tan_x,
          yx: tan_y,
          ..Transform::default()
        };

        match around_center {
          Some(center) => {
            out_transform.dx = tan_x * center.y;
            out_transform.dy = -tan_y * center.x;
          }
          None => {}
        }

        Ok(out_transform)
      }
      ResolvedPaint::Transform {
        xx,
        yx,
        xy,
        yy,
        dx,
        dy,
        paint: _,
      } => Ok(Transform {
        xx: *xx,
        yx: *yx,
        xy: *xy,
        yy: *yy,
        dx: *dx,
        dy: *dy,
      }),
      ResolvedPaint::Translate { dx, dy, .. } => Ok(Transform {
        dx: *dx,
        dy: *dy,
        ..Default::default()
      }),
      ResolvedPaint::ColrLayers { .. }
      | ResolvedPaint::Solid { .. }
      | ResolvedPaint::LinearGradient { .. }
      | ResolvedPaint::RadialGradient { .. }
      | ResolvedPaint::SweepGradient { .. }
      | ResolvedPaint::Glyph { .. }
      | ResolvedPaint::ColrGlyph { .. }
      | ResolvedPaint::Composite { .. } => Err(ReadError::MalformedData(
        "ResolvedPaint cannot be converted into a transform.",
      )),
    }
  }
}
