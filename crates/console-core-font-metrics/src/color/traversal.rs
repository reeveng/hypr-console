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

pub(crate) type PaintDecycler = Decycler<
  u64,
  {
    match console_core_number_conversion::const_u8_index(MAX_TRAVERSAL_DEPTH) {
      Ok(size) => size,
    }
  },
>;

pub(crate) type ColorStopVec = Vec<ColorStop>;

impl From<DecyclerError> for PaintError {
  fn from(value: DecyclerError) -> Self {
    match value {
      DecyclerError::CycleDetected => Self::PaintCycleDetected,
      DecyclerError::DepthLimitExceeded => Self::DepthLimitExceeded,
    }
  }
}

#[doc = " Depth at which we will stop traversing and return an error."]
#[doc = ""]
#[doc = " Used to prevent stack overflows. Also allows us to avoid using a HashSet"]
#[doc = " in no_std builds."]
#[doc = ""]
#[doc = " This limit matches the one used in HarfBuzz:"]
#[doc = " HB_MAX_NESTING_LEVEL: <https://github.com/harfbuzz/harfbuzz/blob/c2f8f35a6cfce43b88552b3eb5c05062ac7007b2/src/hb-limits.hh#L53>"]
#[doc = " hb_paint_context_t: <https://github.com/harfbuzz/harfbuzz/blob/c2f8f35a6cfce43b88552b3eb5c05062ac7007b2/src/OT/Color/COLR/COLR.hh#L74>"]
const MAX_TRAVERSAL_DEPTH: u8 = 64;

#[must_use]
pub(crate) fn get_clipbox_font_units(
  colr_instance: &ColrInstance,
  glyph_id: GlyphId,
) -> core::result::Result<Option<BoundingBox<f32>>, console_core_never::Never> {
  let maybe_clipbox = match match (*colr_instance).v1_clip_box(glyph_id) {
    ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
    ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
  }
  .flatten()
  {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  Ok(Some({
    let Ok(explicit_value) = resolve_clip_box(colr_instance, &maybe_clipbox);
    explicit_value
  }))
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
) -> core::result::Result<(), console_core_never::Never> {
  let color_stop_iter = ({
    let Ok(explicit_value) = stops.resolve(instance);
    explicit_value
  })
  .map(
    <crate::color::ColorStop as ::core::convert::From<
      crate::color::instance::ResolvedColorStop,
    >>::from,
  );
  out_stops.clear();

  for stop in color_stop_iter {
    out_stops.push(stop);
  }

  out_stops.sort_by(|a, b| match a.offset.partial_cmp(&b.offset) {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => Ordering::Equal,
  });

  Ok(())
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
  fn new(
    parent_painter: &'a mut dyn ColorPainter,
    glyph_id: GlyphId,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      fill: GlyphFill::Direct {
        brush_transform: None,
      },
      glyph_id,
      parent_painter,
    })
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
        let Ok(()) = self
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

  fn pop_layer(&mut self) -> core::result::Result<(), console_core_never::Never> {
    self.fill = GlyphFill::Clipped;

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Every COLR child increments recurse_depth and entry rejects depth 64 before invoking another paint callback"
  )
)]
pub(crate) fn traverse_with_callbacks(
  paint: &ResolvedPaint,
  instance: &ColrInstance,
  painter: &mut impl ColorPainter,
  decycler: &mut PaintDecycler,
  resolved_stops: &mut ColorStopVec,
  recurse_depth: u64,
) -> Result<(), PaintError> {
  match crate::explicit_answers::Minimum::from(recurse_depth >= u64::from(MAX_TRAVERSAL_DEPTH)) {
    crate::explicit_answers::Minimum::Reached => return Err(PaintError::DepthLimitExceeded),
    crate::explicit_answers::Minimum::NotReached => {}
  }

  match paint {
    ResolvedPaint::ColrLayers { range } => {
      for layer_index in range.clone() {
        let (layer_paint, paint_id) = (*instance).v1_layer(layer_index)?;
        let mut cycle_guard = decycler.enter(paint_id)?;
        let layer = resolve_paint(instance, &layer_paint)?;
        traverse_with_callbacks(
          &layer,
          instance,
          painter,
          &mut cycle_guard,
          resolved_stops,
          recurse_depth.wrapping_add(1),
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
      let Ok(mut p0) = Point::new(*x0, *y0);
      let Ok(p1) = Point::new(*x1, *y1);
      let Ok(p2) = Point::new(*x2, *y2);

      let dot_product = |a: Point<f32>, b: Point<f32>| -> f32 { a.x * b.x + a.y * b.y };
      let cross_product = |a: Point<f32>, b: Point<f32>| -> f32 { a.x * b.y - a.y * b.x };
      let project_onto = |vector: Point<f32>, point: Point<f32>| -> Point<f32> {
        let squared_length = point.x * point.x + point.y * point.y;
        #[cfg(feature = "libm")]
        let length = libm::sqrtf(squared_length);
        #[cfg(not(feature = "libm"))]
        let length = squared_length.sqrt();

        match crate::explicit_answers::PatternMatch::from(::core::matches!(
          ::core::primitive::f32::classify(length),
          ::core::num::FpCategory::Zero
        )) {
          crate::explicit_answers::PatternMatch::Matched => {
            return Point::default();
          }
          crate::explicit_answers::PatternMatch::Mismatched => {}
        }

        let mut point_normalized = point / length;
        point_normalized *= dot_product(vector, point) / length;
        point_normalized
      };

      let Ok(()) = make_sorted_resolved_stops(color_stops, instance, resolved_stops);

      match crate::explicit_answers::Alternatives::from(
        p1 == p0
          || p2 == p0
          || ::core::matches!(
            ::core::primitive::f32::classify(cross_product((p1) - (p0), (p2) - (p0))),
            ::core::num::FpCategory::Zero
          ),
      ) {
        crate::explicit_answers::Alternatives::Any => {
          match resolved_stops.first() {
            Some(stop) => painter.fill(Brush::Solid {
              palette_index: stop.palette_index,
              alpha: stop.alpha,
            }),
            None => (),
          };

          return Ok(());
        }
        crate::explicit_answers::Alternatives::None => {}
      }

      let mut perpendicular_to_p2 = (p2) - (p0);
      perpendicular_to_p2 = {
        let Ok(value) = Point::new(perpendicular_to_p2.y, -perpendicular_to_p2.x);
        value
      };
      let mut p3 = (p0) + project_onto((p1) - (p0), perpendicular_to_p2);

      let (first_stop, last_stop) = match (
        resolved_stops.first().cloned(),
        resolved_stops.last().cloned(),
      ) {
        (Some(first), Some(last)) => (first, last),
        (None, _) | (_, None) => return Ok(()),
      };
      let mut color_stop_range = last_stop.offset - first_stop.offset;

      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(color_stop_range),
          ::core::num::FpCategory::Zero
        ) && extend != &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => return Ok(()),
        crate::explicit_answers::Requirements::Unmet => {}
      }

      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(color_stop_range),
          ::core::num::FpCategory::Zero
        ) && extend == &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => {
          let mut extra_stop = last_stop;
          extra_stop.offset += 1.0;
          resolved_stops.push(extra_stop);

          color_stop_range = 1.0;
        }
        crate::explicit_answers::Requirements::Unmet => {}
      }

      match crate::explicit_answers::Alternatives::from(
        ::core::primitive::f32::to_bits(color_stop_range) != ::core::primitive::f32::to_bits(1.0)
          || !::core::matches!(
            ::core::primitive::f32::classify(first_stop.offset),
            ::core::num::FpCategory::Zero
          ),
      ) {
        crate::explicit_answers::Alternatives::Any => {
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
        crate::explicit_answers::Alternatives::None => {}
      }

      painter.fill(Brush::LinearGradient {
        p0: (p0),
        p1: p3,
        color_stops: resolved_stops.as_slice(),
        extend: *extend,
      });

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
      let Ok(mut c0) = Point::new(*x0, *y0);
      let Ok(mut c1) = Point::new(*x1, *y1);
      let mut inner_radius = *radius0;
      let mut outer_radius = *radius1;

      let Ok(()) = make_sorted_resolved_stops(color_stops, instance, resolved_stops);

      let (first_stop, last_stop) = match (
        resolved_stops.first().cloned(),
        resolved_stops.last().cloned(),
      ) {
        (Some(first), Some(last)) => (first, last),
        (None, _) | (_, None) => return Ok(()),
      };
      let mut color_stop_range = last_stop.offset - first_stop.offset;

      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(color_stop_range),
          ::core::num::FpCategory::Zero
        ) && extend != &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => return Ok(()),
        crate::explicit_answers::Requirements::Unmet => {}
      }

      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(color_stop_range),
          ::core::num::FpCategory::Zero
        ) && extend == &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => {
          let mut extra_stop = last_stop;
          extra_stop.offset += 1.0;
          resolved_stops.push(extra_stop);
          color_stop_range = 1.0;
        }
        crate::explicit_answers::Requirements::Unmet => {}
      }

      match crate::explicit_answers::Alternatives::from(
        ::core::primitive::f32::to_bits(color_stop_range) != ::core::primitive::f32::to_bits(1.0)
          || !::core::matches!(
            ::core::primitive::f32::classify(first_stop.offset),
            ::core::num::FpCategory::Zero
          ),
      ) {
        crate::explicit_answers::Alternatives::Any => {
          let c0_to_c1 = (c1) - (c0);
          let radius_diff = outer_radius - inner_radius;
          let scale_factor = 1.0 / color_stop_range;

          let c0_offset = c0_to_c1 * first_stop.offset;
          let c1_offset = c0_to_c1 * last_stop.offset;
          let stops_start_offset = first_stop.offset;

          c1 = (c0) + c1_offset;
          c0 += c0_offset;
          outer_radius = inner_radius + radius_diff * last_stop.offset;
          inner_radius += radius_diff * first_stop.offset;

          for stop in resolved_stops.iter_mut() {
            stop.offset = (stop.offset - stops_start_offset) * scale_factor;
          }
        }
        crate::explicit_answers::Alternatives::None => {}
      }

      painter.fill(Brush::RadialGradient {
        c0: (c0),
        r0: inner_radius,
        c1: (c1),
        r1: outer_radius,
        color_stops: resolved_stops.as_slice(),
        extend: *extend,
      });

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

      let start_degrees = sweep_angle_to_degrees(start_angle);
      let end_degrees = sweep_angle_to_degrees(end_angle);

      let sector_angle = end_degrees - start_degrees;

      let Ok(()) = make_sorted_resolved_stops(color_stops, instance, resolved_stops);

      match crate::explicit_answers::Emptiness::from(resolved_stops.is_empty()) {
        crate::explicit_answers::Emptiness::Empty => return Ok(()),
        crate::explicit_answers::Emptiness::NonEmpty => {}
      }

      let (first_stop, last_stop) = match (
        resolved_stops.first().cloned(),
        resolved_stops.last().cloned(),
      ) {
        (Some(first), Some(last)) => (first, last),
        (None, _) | (_, None) => return Ok(()),
      };
      let mut color_stop_range = last_stop.offset - first_stop.offset;

      let mut start_angle_scaled = start_degrees + sector_angle * first_stop.offset;
      let mut end_angle_scaled = start_degrees + sector_angle * last_stop.offset;

      let start_offset = first_stop.offset;

      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(color_stop_range),
          ::core::num::FpCategory::Zero
        ) && extend != &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => return Ok(()),
        crate::explicit_answers::Requirements::Unmet => {}
      }

      match crate::explicit_answers::Requirements::from(
        ::core::matches!(
          ::core::primitive::f32::classify(color_stop_range),
          ::core::num::FpCategory::Zero
        ) && extend == &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => {
          let mut offset_last = last_stop;
          offset_last.offset += 1.0;
          resolved_stops.push(offset_last);
          color_stop_range = 1.0;
        }
        crate::explicit_answers::Requirements::Unmet => {}
      }

      let scale_factor = 1.0 / color_stop_range;

      for shift_stop in resolved_stops.iter_mut() {
        shift_stop.offset = (shift_stop.offset - start_offset) * scale_factor;
      }

      start_angle_scaled = 360.0 - start_angle_scaled;
      end_angle_scaled = 360.0 - end_angle_scaled;

      match crate::explicit_answers::Minimum::from(start_angle_scaled >= end_angle_scaled) {
        crate::explicit_answers::Minimum::Reached => {
          (start_angle_scaled, end_angle_scaled) = (end_angle_scaled, start_angle_scaled);
          resolved_stops.reverse();

          for stop in resolved_stops.iter_mut() {
            stop.offset = 1.0 - stop.offset;
          }
        }
        crate::explicit_answers::Minimum::NotReached => {}
      }

      match crate::explicit_answers::Requirements::from(
        <::core::primitive::f32 as ::core::cmp::PartialOrd>::partial_cmp(
          &start_angle_scaled,
          &end_angle_scaled,
        ) == ::core::option::Option::Some(::core::cmp::Ordering::Equal)
          && extend != &Extend::Pad,
      ) {
        crate::explicit_answers::Requirements::Met => return Ok(()),
        crate::explicit_answers::Requirements::Unmet => {}
      }

      let Ok(point_value) = Point::new(*center_x, *center_y);
      painter.fill(Brush::SweepGradient {
        c0: point_value,
        start_angle: start_angle_scaled,
        end_angle: end_angle_scaled,
        color_stops: resolved_stops.as_slice(),
        extend: *extend,
      });

      Ok(())
    }

    ResolvedPaint::Glyph {
      glyph_id,
      paint: glyph_paint,
    } => {
      let resolved_glyph =
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(*glyph_id);
      let Ok(mut optimizer) = CollectFillGlyphPainter::new(painter, resolved_glyph);
      let fill = resolve_paint(instance, glyph_paint)?;
      let mut result = traverse_with_callbacks(
        &fill,
        instance,
        &mut optimizer,
        decycler,
        resolved_stops,
        recurse_depth.wrapping_add(1),
      );

      match optimizer.fill {
        GlyphFill::Clipped => {
          painter.push_clip_glyph(resolved_glyph);
          let stroke = resolve_paint(instance, glyph_paint)?;
          result = traverse_with_callbacks(
            &stroke,
            instance,
            painter,
            decycler,
            resolved_stops,
            recurse_depth.wrapping_add(1),
          );
          painter.pop_clip();
        }
        GlyphFill::Direct { .. } => {}
      }

      result
    }
    ResolvedPaint::ColrGlyph { glyph_id } => {
      let resolved_glyph =
        <::console_core_font_reading::types::GlyphId as ::core::convert::From<
          ::console_core_font_reading::types::GlyphId16,
        >>::from(*glyph_id);

      let v1_base_glyph = (*instance).v1_base_glyph(resolved_glyph)?;

      let (base_glyph, base_glyph_paint_id) = match v1_base_glyph {
        Some(base) => base,
        None => return Err(PaintError::GlyphNotFound(resolved_glyph)),
      };
      let mut cycle_guard = decycler.enter(base_glyph_paint_id)?;
      let draw_result = painter.paint_cached_color_glyph(resolved_glyph)?;

      match draw_result {
        PaintCachedColorGlyph::Ok => return Ok(()),
        PaintCachedColorGlyph::Unimplemented => {}
      }

      let base = resolve_paint(instance, &base_glyph)?;
      let Ok(clipbox) = get_clipbox_font_units(instance, resolved_glyph);

      match clipbox {
        Some(rect) => {
          painter.push_clip_box(rect);
        }
        None => {}
      }

      let result = traverse_with_callbacks(
        &base,
        instance,
        painter,
        &mut cycle_guard,
        resolved_stops,
        recurse_depth.wrapping_add(1),
      );

      match crate::explicit_answers::Presence::from(clipbox.is_some()) {
        crate::explicit_answers::Presence::Present => {
          painter.pop_clip();
        }
        crate::explicit_answers::Presence::Absent => {}
      }

      result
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
      let transform = paint.try_into()?;
      painter.push_transform(transform);
      let nested = resolve_paint(instance, next_paint)?;
      let result = traverse_with_callbacks(
        &nested,
        instance,
        painter,
        decycler,
        resolved_stops,
        recurse_depth.wrapping_add(1),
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
      let backdrop = resolve_paint(instance, backdrop_paint)?;
      let mut result = traverse_with_callbacks(
        &backdrop,
        instance,
        painter,
        decycler,
        resolved_stops,
        recurse_depth.wrapping_add(1),
      );
      result?;
      painter.push_layer(*mode);
      let source = resolve_paint(instance, source_paint)?;
      result = traverse_with_callbacks(
        &source,
        instance,
        painter,
        decycler,
        resolved_stops,
        recurse_depth.wrapping_add(1),
      );
      let Ok(()) = painter.pop_layer_with_mode(*mode);
      let Ok(()) = painter.pop_layer_with_mode(CompositeMode::SrcOver);
      result
    }
  }
}

pub(crate) fn traverse_v0_range(
  range: &Range<u64>,
  instance: &ColrInstance,
  painter: &mut impl ColorPainter,
) -> Result<(), PaintError> {
  for layer_index in range.clone() {
    let (layer_glyph, palette_index) = (*instance).v0_layer(layer_index)?;
    let Ok(()) = painter.fill_glyph(
      <::console_core_font_reading::types::GlyphId as ::core::convert::From<
        ::console_core_font_reading::types::GlyphId16,
      >>::from(layer_glyph),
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
  fn clipbox_test() -> Result<(), crate::outline::error::DrawError> {
    let colr_font = console_core_font_fixtures::COLRV0V1_VARIABLE;
    let font = FontRef::new(colr_font)?;
    let character = CLIPBOX
      .first()
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    let Ok(mapped) = font.charmap().map(*character);
    let test_glyph_id = mapped.ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture character has no glyph",
    ))?;
    let upem = {
      let head = font.head()?;
      let Ok(value) = head.units_per_em();
      value
    };

    let base_bounding_box = BoundingBox {
      x_min: 0.0,
      x_max: f32::from(upem) / 2.0,
      y_min: f32::from(upem) / 2.0,
      y_max: f32::from(upem),
    };

    const CLIPBOX_SHIFT: f32 = 200.0122;

    #[cfg_attr(
      dylint_lib = "explicit080_macro_budget",
      expect(
        explicit080_macro_budget,
        reason = "Four variation fixtures select different clip box fields by identifier and apply the same bounds check"
      )
    )]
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
      let axes = font.axes();
      let Ok(location) = axes.location([axis_coordinate]);
      let colr = font.colr()?;
      let Ok(coords) = location.coords();
      let Ok(color_instance) = ColrInstance::new(colr, coords);
      let Ok(clip_box) = get_clipbox_font_units(&color_instance, test_glyph_id);
      assert!(clip_box.is_some());
      let actual = clip_box.ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing glyph fixture data",
      ))?;
      assert_eq!(actual, axis_test.2);
    }

    Ok(())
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

    fn pop_layer(&mut self) -> core::result::Result<(), console_core_never::Never> {
      {};

      Ok(())
    }
  }

  #[test]
  fn no_panic_on_empty_colorline()
  -> ::core::result::Result<(), console_core_font_reading::ReadError> {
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

    let font = FontRef::new(test_case)?;
    font.cmap()?;
    font.colr()?;

    let color_glyph = ({
      let Ok(explicit_value) = font.color_glyphs().get_with_format(
        {
          let Ok(value) = GlyphId::new(8447);
          value
        },
        ColorGlyphFormat::ColrV1,
      );
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let _empty_gradient_outcome = color_glyph.paint(LocationRef::default(), &mut NopPainter);
    ::core::result::Result::Ok(())
  }
}
