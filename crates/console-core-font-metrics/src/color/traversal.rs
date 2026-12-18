use alloc::vec::Vec;
use core::{cmp::Ordering, ops::Range};

use console_core_font_reading::{
  tables::colr::{CompositeMode, Extend},
  types::{BoundingBox, GlyphId, Point},
};

use super::{
  Brush, ColorPainter, ColorStop, PaintCachedColorGlyph, PaintError, Transform,
  instance::{
    ColorStops, ColrInstance, ResolvedColorStop, ResolvedPaint, resolve_clip_box, resolve_paint,
  },
};

use crate::decycler::{Decycler, DecyclerError};

pub(crate) type PaintDecycler = Decycler<usize, MAX_TRAVERSAL_DEPTH>;

pub(crate) type ColorStopVec = Vec<ColorStop>;

impl From<DecyclerError> for PaintError {
  fn from(value: DecyclerError) -> Self {
    match value {
      DecyclerError::CycleDetected => Self::PaintCycleDetected,
      DecyclerError::DepthLimitExceeded => Self::DepthLimitExceeded,
    }
  }
}

/// Depth at which we will stop traversing and return an error.
///
/// Used to prevent stack overflows. Also allows us to avoid using a HashSet
/// in no_std builds.
///
/// This limit matches the one used in HarfBuzz:
/// HB_MAX_NESTING_LEVEL: <https://github.com/harfbuzz/harfbuzz/blob/c2f8f35a6cfce43b88552b3eb5c05062ac7007b2/src/hb-limits.hh#L53>
/// hb_paint_context_t: <https://github.com/harfbuzz/harfbuzz/blob/c2f8f35a6cfce43b88552b3eb5c05062ac7007b2/src/OT/Color/COLR/COLR.hh#L74>
const MAX_TRAVERSAL_DEPTH: usize = 64;

pub(crate) fn get_clipbox_font_units(
  colr_instance: &ColrInstance,
  glyph_id: GlyphId,
) -> Option<BoundingBox<f32>> {
  let maybe_clipbox = (*colr_instance).v1_clip_box(glyph_id).ok().flatten()?;
  Some(resolve_clip_box(colr_instance, &maybe_clipbox))
}

impl From<ResolvedColorStop> for ColorStop {
  fn from(resolved_stop: ResolvedColorStop) -> Self {
    ColorStop {
      offset: resolved_stop.offset,
      alpha: resolved_stop.alpha,
      palette_index: resolved_stop.palette_index,
    }
  }
}

fn make_sorted_resolved_stops(
  stops: &ColorStops,
  instance: &ColrInstance,
  out_stops: &mut ColorStopVec,
) {
  let color_stop_iter = stops.resolve(instance).map(|stop| stop.into());
  out_stops.clear();
  for stop in color_stop_iter {
    out_stops.push(stop);
  }
  out_stops.sort_by(|a, b| a.offset.partial_cmp(&b.offset).unwrap_or(Ordering::Equal));
}

#[derive(Clone, Copy)]
enum GlyphFill {
  Direct { brush_transform: Option<Transform> },
  Clipped,
}

struct CollectFillGlyphPainter<'a> {
  fill: GlyphFill,
  glyph_id: GlyphId,
  parent_painter: &'a mut dyn ColorPainter,
}

impl<'a> CollectFillGlyphPainter<'a> {
  fn new(parent_painter: &'a mut dyn ColorPainter, glyph_id: GlyphId) -> Self {
    Self {
      fill: GlyphFill::Direct {
        brush_transform: None,
      },
      glyph_id,
      parent_painter,
    }
  }
}

impl ColorPainter for CollectFillGlyphPainter<'_> {
  fn push_transform(&mut self, transform: Transform) {
    match &mut self.fill {
      GlyphFill::Direct { brush_transform } => match brush_transform {
        None => {
          *brush_transform = Some(transform);
        }
        Some(existing_transform) => {
          *existing_transform *= transform;
        }
      },
      GlyphFill::Clipped => {}
    }
  }

  fn pop_transform(&mut self) {}

  fn fill(&mut self, brush: Brush<'_>) {
    match self.fill {
      GlyphFill::Direct { brush_transform } => {
        self
          .parent_painter
          .fill_glyph(self.glyph_id, brush_transform, brush);
      }
      GlyphFill::Clipped => {}
    }
  }

  fn push_clip_glyph(&mut self, _: GlyphId) {
    self.fill = GlyphFill::Clipped;
  }

  fn push_clip_box(&mut self, _: BoundingBox<f32>) {
    self.fill = GlyphFill::Clipped;
  }

  fn pop_clip(&mut self) {
    self.fill = GlyphFill::Clipped;
  }

  fn push_layer(&mut self, _: CompositeMode) {
    self.fill = GlyphFill::Clipped;
  }

  fn pop_layer(&mut self) {
    self.fill = GlyphFill::Clipped;
  }
}

pub(crate) fn traverse_with_callbacks(
  paint: &ResolvedPaint,
  instance: &ColrInstance,
  painter: &mut impl ColorPainter,
  decycler: &mut PaintDecycler,
  resolved_stops: &mut ColorStopVec,
  recurse_depth: usize,
) -> Result<(), PaintError> {
  match recurse_depth >= MAX_TRAVERSAL_DEPTH {
    true => {
      return Err(PaintError::DepthLimitExceeded);
    }
    false => {}
  }
  match paint {
    ResolvedPaint::ColrLayers { range } => {
      for layer_index in range.clone() {
        let (layer_paint, paint_id) = (*instance).v1_layer(
          ({
            let Ok(value) = console_core_number_conversion::fitted::<_, u64>(layer_index);
            value
          }),
        )?;
        let mut cycle_guard = decycler.enter(
          ({
            let Ok(value) = console_core_number_conversion::index(paint_id);
            value
          }),
        )?;
        traverse_with_callbacks(
          &resolve_paint(instance, &layer_paint)?,
          instance,
          painter,
          &mut cycle_guard,
          resolved_stops,
          recurse_depth + 1,
        )?;
      }
      Ok(())
    }
    ResolvedPaint::Solid {
      palette_index,
      alpha,
    } => {
      painter.fill(Brush::Solid {
        palette_index: *palette_index,
        alpha: *alpha,
      });
      Ok(())
    }
    ResolvedPaint::LinearGradient {
      x0,
      y0,
      x1,
      y1,
      x2,
      y2,
      color_stops,
      extend,
    } => {
      let mut p0 = ({
        let Ok(value) = Point::new(*x0, *y0);
        value
      });
      let p1 = ({
        let Ok(value) = Point::new(*x1, *y1);
        value
      });
      let p2 = ({
        let Ok(value) = Point::new(*x2, *y2);
        value
      });

      let dot_product = |a: Point<f32>, b: Point<f32>| -> f32 { a.x * b.x + a.y * b.y };
      let cross_product = |a: Point<f32>, b: Point<f32>| -> f32 { a.x * b.y - a.y * b.x };
      let project_onto = |vector: Point<f32>, point: Point<f32>| -> Point<f32> {
        let squared_length = point.x * point.x + point.y * point.y;
        #[cfg(feature = "libm")]
        let length = libm::sqrtf(squared_length);
        #[cfg(not(feature = "libm"))]
        let length = squared_length.sqrt();

        match length == 0.0 {
          true => {
            return Point::default();
          }
          false => {}
        }
        let mut point_normalized = point / length;
        point_normalized *= dot_product(vector, point) / length;
        point_normalized
      };

      make_sorted_resolved_stops(color_stops, instance, resolved_stops);

      match p1 == p0 || p2 == p0 || cross_product((p1) - (p0), (p2) - (p0)) == 0.0 {
        true => {
          match resolved_stops.first() {
            Some(stop) => {
              painter.fill(Brush::Solid {
                palette_index: stop.palette_index,
                alpha: stop.alpha,
              });
            }
            None => {}
          };
          return Ok(());
        }
        false => {}
      }

      let mut perpendicular_to_p2 = (p2) - (p0);
      perpendicular_to_p2 = ({
        let Ok(value) = Point::new(perpendicular_to_p2.y, -perpendicular_to_p2.x);
        value
      });
      let mut p3 = (p0) + project_onto((p1) - (p0), perpendicular_to_p2);

      match (
        resolved_stops.first().cloned(),
        resolved_stops.last().cloned(),
      ) {
        (None, _) | (_, None) => {}
        (Some(first_stop), Some(last_stop)) => {
          let mut color_stop_range = last_stop.offset - first_stop.offset;

          match color_stop_range == 0.0 && extend != &Extend::Pad {
            true => {
              return Ok(());
            }
            false => {}
          }

          match color_stop_range == 0.0 && extend == &Extend::Pad {
            true => {
              let mut extra_stop = last_stop;
              extra_stop.offset += 1.0;
              resolved_stops.push(extra_stop);

              color_stop_range = 1.0;
            }
            false => {}
          }

          debug_assert!(color_stop_range != 0.0);

          match color_stop_range != 1.0 || first_stop.offset != 0.0 {
            true => {
              let p0_p3 = p3 - (p0);
              let p0_offset = p0_p3 * first_stop.offset;
              let p3_offset = p0_p3 * last_stop.offset;

              p3 = (p0) + p3_offset;
              p0 += p0_offset;

              let scale_factor = 1.0 / color_stop_range;
              let start_offset = first_stop.offset;

              for stop in resolved_stops.iter_mut() {
                stop.offset = (stop.offset - start_offset) * scale_factor;
              }
            }
            false => {}
          }

          painter.fill(Brush::LinearGradient {
            p0: (p0),
            p1: p3,
            color_stops: resolved_stops.as_slice(),
            extend: *extend,
          });
        }
      }

      Ok(())
    }
    ResolvedPaint::RadialGradient {
      x0,
      y0,
      radius0,
      x1,
      y1,
      radius1,
      color_stops,
      extend,
    } => {
      let mut c0 = ({
        let Ok(value) = Point::new(*x0, *y0);
        value
      });
      let mut c1 = ({
        let Ok(value) = Point::new(*x1, *y1);
        value
      });
      let mut radius0 = *radius0;
      let mut radius1 = *radius1;

      make_sorted_resolved_stops(color_stops, instance, resolved_stops);

      match (
        resolved_stops.first().cloned(),
        resolved_stops.last().cloned(),
      ) {
        (None, _) | (_, None) => {}
        (Some(first_stop), Some(last_stop)) => {
          let mut color_stop_range = last_stop.offset - first_stop.offset;

          match color_stop_range == 0.0 && extend != &Extend::Pad {
            true => {
              return Ok(());
            }
            false => {}
          }

          match color_stop_range == 0.0 && extend == &Extend::Pad {
            true => {
              let mut extra_stop = last_stop;
              extra_stop.offset += 1.0;
              resolved_stops.push(extra_stop);
              color_stop_range = 1.0;
            }
            false => {}
          }

          debug_assert!(color_stop_range != 0.0);

          match color_stop_range != 1.0 || first_stop.offset != 0.0 {
            true => {
              let c0_to_c1 = (c1) - (c0);
              let radius_diff = radius1 - radius0;
              let scale_factor = 1.0 / color_stop_range;

              let c0_offset = c0_to_c1 * first_stop.offset;
              let c1_offset = c0_to_c1 * last_stop.offset;
              let stops_start_offset = first_stop.offset;

              c1 = (c0) + c1_offset;
              c0 += c0_offset;
              radius1 = radius0 + radius_diff * last_stop.offset;
              radius0 += radius_diff * first_stop.offset;

              for stop in resolved_stops.iter_mut() {
                stop.offset = (stop.offset - stops_start_offset) * scale_factor;
              }
            }
            false => {}
          }

          painter.fill(Brush::RadialGradient {
            c0: (c0),
            r0: radius0,
            c1: (c1),
            r1: radius1,
            color_stops: resolved_stops.as_slice(),
            extend: *extend,
          });
        }
      }
      Ok(())
    }
    ResolvedPaint::SweepGradient {
      center_x,
      center_y,
      start_angle,
      end_angle,
      color_stops,
      extend,
    } => {
      let sweep_angle_to_degrees = |angle| angle * 180.0 + 180.0;

      let start_angle = sweep_angle_to_degrees(start_angle);
      let end_angle = sweep_angle_to_degrees(end_angle);

      let sector_angle = end_angle - start_angle;

      make_sorted_resolved_stops(color_stops, instance, resolved_stops);
      match resolved_stops.is_empty() {
        true => {
          return Ok(());
        }
        false => {}
      }

      match (
        resolved_stops.first().cloned(),
        resolved_stops.last().cloned(),
      ) {
        (None, _) | (_, None) => {}
        (Some(first_stop), Some(last_stop)) => {
          let mut color_stop_range = last_stop.offset - first_stop.offset;

          let mut start_angle_scaled = start_angle + sector_angle * first_stop.offset;
          let mut end_angle_scaled = start_angle + sector_angle * last_stop.offset;

          let start_offset = first_stop.offset;

          match color_stop_range == 0.0 && extend != &Extend::Pad {
            true => {
              return Ok(());
            }
            false => {}
          }

          match color_stop_range == 0.0 && extend == &Extend::Pad {
            true => {
              let mut offset_last = last_stop;
              offset_last.offset += 1.0;
              resolved_stops.push(offset_last);
              color_stop_range = 1.0;
            }
            false => {}
          }

          debug_assert!(color_stop_range != 0.0);

          let scale_factor = 1.0 / color_stop_range;

          for shift_stop in resolved_stops.iter_mut() {
            shift_stop.offset = (shift_stop.offset - start_offset) * scale_factor;
          }

          start_angle_scaled = 360.0 - start_angle_scaled;
          end_angle_scaled = 360.0 - end_angle_scaled;

          match start_angle_scaled >= end_angle_scaled {
            true => {
              (start_angle_scaled, end_angle_scaled) = (end_angle_scaled, start_angle_scaled);
              resolved_stops.reverse();
              for stop in resolved_stops.iter_mut() {
                stop.offset = 1.0 - stop.offset;
              }
            }
            false => {}
          }

          match start_angle_scaled == end_angle_scaled && extend != &Extend::Pad {
            true => {
              return Ok(());
            }
            false => {}
          }

          painter.fill(Brush::SweepGradient {
            c0: ({
              let Ok(value) = Point::new(*center_x, *center_y);
              value
            }),
            start_angle: start_angle_scaled,
            end_angle: end_angle_scaled,
            color_stops: resolved_stops.as_slice(),
            extend: *extend,
          });
        }
      }
      Ok(())
    }

    ResolvedPaint::Glyph { glyph_id, paint } => {
      let glyph_id = (*glyph_id).into();
      let mut optimizer = CollectFillGlyphPainter::new(painter, glyph_id);
      let mut result = traverse_with_callbacks(
        &resolve_paint(instance, paint)?,
        instance,
        &mut optimizer,
        decycler,
        resolved_stops,
        recurse_depth + 1,
      );

      match optimizer.fill {
        GlyphFill::Clipped => {
          painter.push_clip_glyph(glyph_id);
          result = traverse_with_callbacks(
            &resolve_paint(instance, paint)?,
            instance,
            painter,
            decycler,
            resolved_stops,
            recurse_depth + 1,
          );
          painter.pop_clip();
        }
        GlyphFill::Direct { .. } => {}
      }

      result
    }
    ResolvedPaint::ColrGlyph { glyph_id } => {
      let glyph_id = (*glyph_id).into();
      match (*instance).v1_base_glyph(glyph_id)? {
        Some((base_glyph, base_glyph_paint_id)) => {
          let mut cycle_guard = decycler.enter(
            ({
              let Ok(value) = console_core_number_conversion::index(base_glyph_paint_id);
              value
            }),
          )?;
          let draw_result = painter.paint_cached_color_glyph(glyph_id)?;
          match draw_result {
            PaintCachedColorGlyph::Ok => Ok(()),
            PaintCachedColorGlyph::Unimplemented => {
              let clipbox = get_clipbox_font_units(instance, glyph_id);

              match clipbox {
                Some(rect) => {
                  painter.push_clip_box(rect);
                }
                None => {}
              }

              let result = traverse_with_callbacks(
                &resolve_paint(instance, &base_glyph)?,
                instance,
                painter,
                &mut cycle_guard,
                resolved_stops,
                recurse_depth + 1,
              );
              match clipbox.is_some() {
                true => {
                  painter.pop_clip();
                }
                false => {}
              }
              result
            }
          }
        }
        None => Err(PaintError::GlyphNotFound(glyph_id)),
      }
    }
    ResolvedPaint::Transform {
      paint: next_paint, ..
    }
    | ResolvedPaint::Translate {
      paint: next_paint, ..
    }
    | ResolvedPaint::Scale {
      paint: next_paint, ..
    }
    | ResolvedPaint::Rotate {
      paint: next_paint, ..
    }
    | ResolvedPaint::Skew {
      paint: next_paint, ..
    } => {
      painter.push_transform(paint.try_into()?);
      let result = traverse_with_callbacks(
        &resolve_paint(instance, next_paint)?,
        instance,
        painter,
        decycler,
        resolved_stops,
        recurse_depth + 1,
      );
      painter.pop_transform();
      result
    }
    ResolvedPaint::Composite {
      source_paint,
      mode,
      backdrop_paint,
    } => {
      painter.push_layer(CompositeMode::SrcOver);
      let mut result = traverse_with_callbacks(
        &resolve_paint(instance, backdrop_paint)?,
        instance,
        painter,
        decycler,
        resolved_stops,
        recurse_depth + 1,
      );
      result?;
      painter.push_layer(*mode);
      result = traverse_with_callbacks(
        &resolve_paint(instance, source_paint)?,
        instance,
        painter,
        decycler,
        resolved_stops,
        recurse_depth + 1,
      );
      painter.pop_layer_with_mode(*mode);
      painter.pop_layer_with_mode(CompositeMode::SrcOver);
      result
    }
  }
}

pub(crate) fn traverse_v0_range(
  range: &Range<usize>,
  instance: &ColrInstance,
  painter: &mut impl ColorPainter,
) -> Result<(), PaintError> {
  for layer_index in range.clone() {
    let (layer_glyph, palette_index) = (*instance).v0_layer(
      ({
        let Ok(value) = console_core_number_conversion::fitted::<_, u64>(layer_index);
        value
      }),
    )?;
    painter.fill_glyph(
      layer_glyph.into(),
      None,
      Brush::Solid {
        palette_index,
        alpha: 1.0,
      },
    );
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_font_reading::types::GlyphId;
  use console_core_font_reading::{FontRef, TableProvider, types::BoundingBox};

  use crate::{
    MetadataProvider,
    color::{
      Brush, ColorGlyphFormat, ColorPainter, CompositeMode, Transform, instance::ColrInstance,
      traversal::get_clipbox_font_units, traversal_tests::test_glyph_defs::CLIPBOX,
    },
    prelude::LocationRef,
  };

  #[test]
  fn clipbox_test() {
    let colr_font = console_core_font_fixtures::COLRV0V1_VARIABLE;
    let font = FontRef::new(colr_font).unwrap();
    let test_glyph_id = font.charmap().map(CLIPBOX[0]).unwrap();
    let upem = ({
      let Ok(value) = font.head().unwrap().units_per_em();
      value
    });

    let base_bounding_box = BoundingBox {
      x_min: 0.0,
      x_max: f32::from(upem) / 2.0,
      y_min: f32::from(upem) / 2.0,
      y_max: f32::from(upem),
    };

    const CLIPBOX_SHIFT: f32 = 200.0122;

    macro_rules! test_entry {
      ($axis:literal, $shift:expr, $field:ident) => {
        (
          $axis,
          $shift,
          BoundingBox {
            $field: base_bounding_box.$field + ($shift),
            ..base_bounding_box
          },
        )
      };
    }

    let test_data_expectations = [
      ("", 0.0, base_bounding_box),
      test_entry!("CLXI", CLIPBOX_SHIFT, x_min),
      test_entry!("CLXA", -CLIPBOX_SHIFT, x_max),
      test_entry!("CLYI", CLIPBOX_SHIFT, y_min),
      test_entry!("CLYA", -CLIPBOX_SHIFT, y_max),
    ];

    for axis_test in test_data_expectations {
      let axis_coordinate = (axis_test.0, axis_test.1);
      let location = ({
        let value = font.axes();
        value
      })
      .location([axis_coordinate]);
      let color_instance = ColrInstance::new(font.colr().unwrap(), location.coords());
      let clip_box = get_clipbox_font_units(&color_instance, test_glyph_id);
      assert!(clip_box.is_some());
      assert!(
        clip_box.unwrap() == axis_test.2,
        "Clip boxes do not match. Actual: {:?}, expected: {:?}",
        clip_box.unwrap(),
        axis_test.2
      );
    }
  }

  struct NopPainter;

  impl ColorPainter for NopPainter {
    fn push_transform(&mut self, _transform: Transform) {}

    fn pop_transform(&mut self) {}

    fn push_clip_glyph(&mut self, _glyph_id: GlyphId) {}

    fn push_clip_box(&mut self, _clip_box: BoundingBox<f32>) {}

    fn pop_clip(&mut self) {}

    fn fill(&mut self, _brush: Brush<'_>) {}

    fn push_layer(&mut self, _composite_mode: CompositeMode) {}

    fn pop_layer(&mut self) {}
  }

  #[test]
  fn no_panic_on_empty_colorline() {
    let test_case = &[
      0, 1, 0, 0, 0, 3, 32, 32, 32, 32, 32, 32, 0, 32, 32, 32, 32, 32, 32, 32, 255, 32, 32, 32,
      32, 32, 32, 32, 67, 79, 76, 82, 32, 32, 32, 32, 0, 0, 0, 229, 0, 0, 0, 178, 99, 109, 97,
      112, 32, 32, 32, 32, 0, 0, 0, 10, 0, 0, 1, 32, 32, 32, 32, 255, 32, 32, 32, 0, 4, 32, 255,
      32, 32, 0, 32, 32, 32, 32, 32, 32, 32, 255, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 255, 32, 0, 0, 32, 32, 0, 0, 0, 57,
      32, 32, 32, 32, 32, 32, 32, 255, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 0, 0, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 0, 0, 0, 4, 32, 32, 32, 32, 32, 32, 32, 32, 32, 0, 0, 0, 1, 32, 32, 32, 32, 32, 32,
      255, 0, 0, 0, 40, 32, 32, 32, 32, 32, 32, 32, 255, 255, 32, 32, 32, 4, 0, 0, 32, 32, 32,
      32, 32, 0, 0, 0, 0, 0, 0, 0, 0, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 0, 0, 32, 32, 32, 255, 255, 255, 255, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 255, 255, 255, 255,
      255, 255, 255, 255, 255, 255, 255, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
      32, 32, 32, 32, 32, 255, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32, 32,
    ];

    let font = FontRef::new(test_case).unwrap();
    font.cmap().unwrap();
    font.colr().unwrap();

    let color_glyph = font
      .color_glyphs()
      .get_with_format(
        ({
          let Ok(value) = GlyphId::new(8447);
          value
        }),
        ColorGlyphFormat::ColrV1,
      )
      .unwrap();
    let _ = color_glyph.paint(LocationRef::default(), &mut NopPainter);
  }
}
