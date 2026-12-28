use alloc::vec::Vec;
use console_core_never::Never;
use core::{cmp::Ordering, ops::Range};

use console_core_font_reading::{
  tables::colr::{CompositeMode, Extend},
  types::{BoundingBox, GlyphId, Point},
};

use super::{
  Brush, ColorPainter, ColorStop, PaintCachedColorGlyph, PaintError, Transform,
  instance::{
    ColorStops, ColrInstance, ResolvedColorStop, ResolvedFill, ResolvedPaint, resolve_clip_box,
    resolve_paint,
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

pub(crate) struct TraverseWalk<'instance, 'walk, P> {
  pub(crate) instance: &'walk ColrInstance<'instance>,
  pub(crate) painter: &'walk mut P,
  pub(crate) decycler: &'walk mut PaintDecycler,
  pub(crate) resolved_stops: &'walk mut ColorStopVec,
}

pub(crate) fn traverse_with_callbacks<'instance, P: ColorPainter>(
  paint: &ResolvedPaint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  traverse_paint(paint, walk, MAX_TRAVERSAL_DEPTH)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each paint consumes one level before dispatch and rejects exhausted paths before invoking the painter"
  )
)]
fn traverse_paint<'instance, P: ColorPainter>(
  paint: &ResolvedPaint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  remaining: u8,
) -> Result<(), PaintError> {
  let child_levels = remaining
    .checked_sub(1)
    .ok_or(PaintError::DepthLimitExceeded)?;

  traverse_resolved_paint(paint, walk, child_levels)
}

fn traverse_fill<'instance, P: ColorPainter>(
  fill: &ResolvedFill<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  match fill {
    ResolvedFill::Solid {
      palette_index,
      alpha,
    } => {
      walk.painter.fill(Brush::Solid {
        palette_index: *palette_index,
        alpha: *alpha,
      });
      Ok(())
    }
    ResolvedFill::LinearGradient {
      x0,
      y0,
      x1,
      y1,
      x2,
      y2,
      color_stops,
      extend,
    } => traverse_linear_gradient_fields(
      LinearGradientPoints {
        p0: Point { x: *x0, y: *y0 },
        p1: Point { x: *x1, y: *y1 },
        p2: Point { x: *x2, y: *y2 },
      },
      color_stops,
      *extend,
      walk,
    ),
    ResolvedFill::RadialGradient {
      x0,
      y0,
      radius0,
      x1,
      y1,
      radius1,
      color_stops,
      extend,
    } => traverse_radial_gradient_fields(
      RadialGradientShape {
        centers: Point { x: *x0, y: *y0 }..Point { x: *x1, y: *y1 },
        radii: *radius0..*radius1,
      },
      color_stops,
      *extend,
      walk,
    ),
    ResolvedFill::SweepGradient {
      center_x,
      center_y,
      start_angle,
      end_angle,
      color_stops,
      extend,
    } => traverse_sweep_gradient_fields(
      SweepGradientShape {
        center: Point {
          x: *center_x,
          y: *center_y,
        },
        angles: *start_angle..*end_angle,
      },
      color_stops,
      *extend,
      walk,
    ),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_glyph_source<'instance, P: ColorPainter>(
  glyph: console_core_font_reading::types::GlyphId16,
  child: Option<&console_core_font_reading::tables::colr::Paint<'_>>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  match child {
    Some(paint) => traverse_glyph_fields(glyph, paint, walk, child_levels),
    None => traverse_colr_glyph(glyph, walk, child_levels),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_resolved_paint<'instance, P: ColorPainter>(
  paint: &ResolvedPaint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  match paint {
    ResolvedPaint::ColrLayers { range } => traverse_colr_layers(range, walk, child_levels),
    ResolvedPaint::Fill(fill) => traverse_fill(fill, walk),
    ResolvedPaint::Glyph {
      glyph_id,
      paint: child,
    } => traverse_glyph_source(*glyph_id, child.as_ref(), walk, child_levels),
    ResolvedPaint::Composite {
      source_paint,
      mode,
      backdrop_paint,
    } => traverse_composite_fields(source_paint, *mode, backdrop_paint, walk, child_levels),
    ResolvedPaint::Transform { paint: child, .. }
    | ResolvedPaint::Translate { paint: child, .. }
    | ResolvedPaint::Scale { paint: child, .. }
    | ResolvedPaint::Rotate { paint: child, .. }
    | ResolvedPaint::Skew { paint: child, .. } => {
      traverse_transform_paint(paint, child, walk, child_levels)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_colr_layers<'instance, P: ColorPainter>(
  range: &Range<u64>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  for layer_index in range.clone() {
    traverse_one_colr_layer(layer_index, walk, child_levels)?;
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_one_colr_layer<'instance, P: ColorPainter>(
  layer_index: u64,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  let (layer_paint, paint_id) = (*walk.instance).v1_layer(layer_index)?;
  let mut cycle_guard = walk.decycler.enter(paint_id)?;
  let layer = resolve_paint(walk.instance, &layer_paint)?;
  let mut nested = TraverseWalk {
    instance: walk.instance,
    painter: walk.painter,
    decycler: &mut cycle_guard,
    resolved_stops: walk.resolved_stops,
  };

  traverse_paint(&layer, &mut nested, child_levels)
}

struct LinearGradientPoints {
  p0: Point<f32>,
  p1: Point<f32>,
  p2: Point<f32>,
}

fn linear_endpoint(points: &LinearGradientPoints) -> Result<Point<f32>, Never> {
  let vector = points.p1 - points.p0;
  let axis = points.p2 - points.p0;
  let point = Point {
    x: axis.y,
    y: -axis.x,
  };
  let squared_length = point.x * point.x + point.y * point.y;
  #[cfg(feature = "libm")]
  let length = libm::sqrtf(squared_length);
  #[cfg(not(feature = "libm"))]
  let length = squared_length.sqrt();

  let projected = match length.classify() {
    core::num::FpCategory::Zero => Point::default(),
    core::num::FpCategory::Normal
    | core::num::FpCategory::Subnormal
    | core::num::FpCategory::Infinite
    | core::num::FpCategory::Nan => {
      let dot = vector.x * point.x + vector.y * point.y;
      let mut normalized = point / length;
      normalized *= dot / length;

      normalized
    }
  };

  Ok(points.p0 + projected)
}

fn traverse_linear_gradient_fields<'instance, P: ColorPainter>(
  points: LinearGradientPoints,
  color_stops: &ColorStops<'_>,
  extend: Extend,
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  let Ok(()) = make_sorted_resolved_stops(color_stops, walk.instance, walk.resolved_stops);
  let Ok(degenerate) = linear_gradient_is_degenerate(&points);

  match degenerate {
    crate::explicit_answers::Alternatives::Any => fill_first_resolved_stop(walk),
    crate::explicit_answers::Alternatives::None => {
      fill_shaped_linear_gradient(points, extend, walk)
    }
  }
}

fn linear_gradient_is_degenerate(
  points: &LinearGradientPoints,
) -> Result<crate::explicit_answers::Alternatives, Never> {
  let a = points.p1 - points.p0;
  let b = points.p2 - points.p0;
  let cross = a.x * b.y - a.y * b.x;

  Ok(
    match (
      [&points.p1, &points.p2].contains(&&points.p0),
      cross.classify(),
    ) {
      (true, _) | (_, core::num::FpCategory::Zero) => crate::explicit_answers::Alternatives::Any,
      _ => crate::explicit_answers::Alternatives::None,
    },
  )
}

fn fill_first_resolved_stop<'instance, P: ColorPainter>(
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  match walk.resolved_stops.first() {
    Some(stop) => {
      walk.painter.fill(Brush::Solid {
        palette_index: stop.palette_index,
        alpha: stop.alpha,
      });
    }
    None => (),
  }

  Ok(())
}

#[derive(Debug, PartialEq)]
enum StopMapping {
  Skip,
  Original,
  Scale(Range<f32>),
}

#[derive(Clone, Copy, PartialEq)]
enum GradientSpace {
  Distance,
  Angle,
}

#[doc = "Keep the original bounds for geometry even when padding adds a synthetic stop."]
fn normalize_stops(
  stops: &mut ColorStopVec,
  extend: Extend,
  space: GradientSpace,
) -> Result<StopMapping, Never> {
  let (offsets, mut last) = match (stops.first(), stops.last()) {
    (Some(first), Some(last)) => (first.offset..last.offset, last.clone()),
    (None, _) | (_, None) => return Ok(StopMapping::Skip),
  };
  let span = offsets.end - offsets.start;
  let zero = matches!(span.classify(), core::num::FpCategory::Zero);
  let width = match (zero, extend) {
    (false, _) => span,
    (true, Extend::Pad) => {
      last.offset += 1.0;
      stops.push(last);

      1.0
    }
    (true, _) => return Ok(StopMapping::Skip),
  };
  map_offsets(stops, space, (offsets, width))
}

fn map_offsets(
  stops: &mut ColorStopVec,
  space: GradientSpace,
  (offsets, width): (Range<f32>, f32),
) -> Result<StopMapping, Never> {
  match (
    space,
    width.to_bits() == 1.0_f32.to_bits(),
    offsets.start.classify(),
  ) {
    (GradientSpace::Distance, true, core::num::FpCategory::Zero) => Ok(StopMapping::Original),
    _ => {
      let factor = 1.0 / width;

      for stop in stops {
        stop.offset = (stop.offset - offsets.start) * factor;
      }

      Ok(StopMapping::Scale(offsets))
    }
  }
}

fn scale_points(
  points: Range<Point<f32>>,
  offsets: &Range<f32>,
) -> Result<Range<Point<f32>>, Never> {
  let delta = points.end - points.start;

  Ok((points.start + delta * offsets.start)..(points.start + delta * offsets.end))
}

fn fill_shaped_linear_gradient<'instance, P: ColorPainter>(
  points: LinearGradientPoints,
  extend: Extend,
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  let Ok(end) = linear_endpoint(&points);
  let Ok(mapping) = normalize_stops(walk.resolved_stops, extend, GradientSpace::Distance);
  let line = match mapping {
    StopMapping::Skip => return Ok(()),
    StopMapping::Original => points.p0..end,
    StopMapping::Scale(offsets) => {
      let Ok(scaled) = scale_points(points.p0..end, &offsets);

      scaled
    }
  };
  walk.painter.fill(Brush::LinearGradient {
    p0: line.start,
    p1: line.end,
    color_stops: walk.resolved_stops.as_slice(),
    extend,
  });

  Ok(())
}

struct RadialGradientShape {
  centers: Range<Point<f32>>,
  radii: Range<f32>,
}

fn traverse_radial_gradient_fields<'instance, P: ColorPainter>(
  mut shape: RadialGradientShape,
  color_stops: &ColorStops<'_>,
  extend: Extend,
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  let Ok(()) = make_sorted_resolved_stops(color_stops, walk.instance, walk.resolved_stops);
  let Ok(mapping) = normalize_stops(walk.resolved_stops, extend, GradientSpace::Distance);

  match mapping {
    StopMapping::Skip => return Ok(()),
    StopMapping::Original => {}
    StopMapping::Scale(offsets) => {
      let Ok(centers) = scale_points(shape.centers, &offsets);
      shape.centers = centers;
      let difference = shape.radii.end - shape.radii.start;
      shape.radii.end = shape.radii.start + difference * offsets.end;
      shape.radii.start += difference * offsets.start;
    }
  }

  walk.painter.fill(Brush::RadialGradient {
    c0: shape.centers.start,
    r0: shape.radii.start,
    c1: shape.centers.end,
    r1: shape.radii.end,
    color_stops: walk.resolved_stops.as_slice(),
    extend,
  });

  Ok(())
}

struct SweepGradientShape {
  center: Point<f32>,
  angles: Range<f32>,
}

fn traverse_sweep_gradient_fields<'instance, P: ColorPainter>(
  shape: SweepGradientShape,
  color_stops: &ColorStops<'_>,
  extend: Extend,
  walk: &mut TraverseWalk<'instance, '_, P>,
) -> Result<(), PaintError> {
  let Ok(()) = make_sorted_resolved_stops(color_stops, walk.instance, walk.resolved_stops);
  let Ok(mapping) = normalize_stops(walk.resolved_stops, extend, GradientSpace::Angle);
  let offsets = match mapping {
    StopMapping::Skip => return Ok(()),
    StopMapping::Original => 0.0..1.0,
    StopMapping::Scale(offsets) => offsets,
  };
  let Ok(angles) = sweep_angles(shape.angles, offsets, walk.resolved_stops);
  let equal = angles.start.partial_cmp(&angles.end) == Some(Ordering::Equal);

  match (equal, extend) {
    (true, Extend::Pad) | (false, _) => walk.painter.fill(Brush::SweepGradient {
      c0: shape.center,
      start_angle: angles.start,
      end_angle: angles.end,
      color_stops: walk.resolved_stops.as_slice(),
      extend,
    }),
    (true, _) => {}
  }

  Ok(())
}

fn sweep_angles(
  angles: Range<f32>,
  offsets: Range<f32>,
  stops: &mut [ColorStop],
) -> Result<Range<f32>, Never> {
  let start = angles.start * 180.0 + 180.0;
  let end = angles.end * 180.0 + 180.0;
  let sector = end - start;
  let from = 360.0 - (start + sector * offsets.start);
  let to = 360.0 - (start + sector * offsets.end);

  match crate::explicit_answers::Minimum::from(from >= to) {
    crate::explicit_answers::Minimum::Reached => {
      stops.reverse();

      for stop in stops {
        stop.offset = 1.0 - stop.offset;
      }

      Ok(to..from)
    }
    crate::explicit_answers::Minimum::NotReached => Ok(from..to),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_glyph_fields<'instance, P: ColorPainter>(
  glyph_id: console_core_font_reading::types::GlyphId16,
  glyph_paint: &console_core_font_reading::tables::colr::Paint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  let resolved_glyph = <::console_core_font_reading::types::GlyphId as ::core::convert::From<
    ::console_core_font_reading::types::GlyphId16,
  >>::from(glyph_id);
  let Ok(mut optimizer) = CollectFillGlyphPainter::new(walk.painter, resolved_glyph);
  let fill = resolve_paint(walk.instance, glyph_paint)?;
  let mut nested = TraverseWalk {
    instance: walk.instance,
    painter: &mut optimizer,
    decycler: walk.decycler,
    resolved_stops: walk.resolved_stops,
  };
  let mut result = traverse_paint(&fill, &mut nested, child_levels);
  let glyph_fill = optimizer.fill;

  match glyph_fill {
    GlyphFill::Clipped => {
      result = traverse_clipped_glyph(glyph_paint, resolved_glyph, walk, child_levels);
    }
    GlyphFill::Direct { .. } => {}
  }

  result
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_clipped_glyph<'instance, P: ColorPainter>(
  glyph_paint: &console_core_font_reading::tables::colr::Paint<'_>,
  resolved_glyph: GlyphId,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  walk.painter.push_clip_glyph(resolved_glyph);
  let stroke = resolve_paint(walk.instance, glyph_paint)?;
  let result = traverse_paint(&stroke, walk, child_levels);
  walk.painter.pop_clip();

  result
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_colr_glyph<'instance, P: ColorPainter>(
  glyph_id: console_core_font_reading::types::GlyphId16,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  let resolved_glyph = <::console_core_font_reading::types::GlyphId as ::core::convert::From<
    ::console_core_font_reading::types::GlyphId16,
  >>::from(glyph_id);
  let v1_base_glyph = (*walk.instance).v1_base_glyph(resolved_glyph)?;

  traverse_found_colr_glyph(resolved_glyph, v1_base_glyph, walk, child_levels)
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_found_colr_glyph<'instance, P: ColorPainter>(
  resolved_glyph: GlyphId,
  v1_base_glyph: Option<(console_core_font_reading::tables::colr::Paint<'_>, u64)>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  let (base_glyph, base_glyph_paint_id) =
    v1_base_glyph.ok_or(PaintError::GlyphNotFound(resolved_glyph))?;
  let mut cycle_guard = walk.decycler.enter(base_glyph_paint_id)?;
  let draw_result = walk.painter.paint_cached_color_glyph(resolved_glyph)?;

  match draw_result {
    PaintCachedColorGlyph::Ok => Ok(()),
    PaintCachedColorGlyph::Unimplemented => traverse_uncached_colr_glyph(
      resolved_glyph,
      &base_glyph,
      &mut TraverseWalk {
        instance: walk.instance,
        painter: walk.painter,
        decycler: &mut cycle_guard,
        resolved_stops: walk.resolved_stops,
      },
      child_levels,
    ),
  }
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_uncached_colr_glyph<'instance, P: ColorPainter>(
  resolved_glyph: GlyphId,
  base_glyph: &console_core_font_reading::tables::colr::Paint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  let base = resolve_paint(walk.instance, base_glyph)?;
  let Ok(clipbox) = get_clipbox_font_units(walk.instance, resolved_glyph);

  match clipbox {
    Some(rect) => {
      walk.painter.push_clip_box(rect);
    }
    None => {}
  }

  let result = traverse_paint(&base, walk, child_levels);

  match crate::explicit_answers::Presence::from(clipbox.is_some()) {
    crate::explicit_answers::Presence::Present => {
      walk.painter.pop_clip();
    }
    crate::explicit_answers::Presence::Absent => {}
  }

  result
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_transform_paint<'instance, P: ColorPainter>(
  paint: &ResolvedPaint<'_>,
  next_paint: &console_core_font_reading::tables::colr::Paint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  let transform = paint.try_into()?;
  walk.painter.push_transform(transform);
  let nested = resolve_paint(walk.instance, next_paint)?;
  let result = traverse_paint(&nested, walk, child_levels);
  walk.painter.pop_transform();

  result
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "Each child reenters traverse_paint with the remaining levels already decremented for its parent"
  )
)]
fn traverse_composite_fields<'instance, P: ColorPainter>(
  source_paint: &console_core_font_reading::tables::colr::Paint<'_>,
  mode: CompositeMode,
  backdrop_paint: &console_core_font_reading::tables::colr::Paint<'_>,
  walk: &mut TraverseWalk<'instance, '_, P>,
  child_levels: u8,
) -> Result<(), PaintError> {
  walk.painter.push_layer(CompositeMode::SrcOver);
  let backdrop = resolve_paint(walk.instance, backdrop_paint)?;
  let mut result = traverse_paint(&backdrop, walk, child_levels);
  result?;
  walk.painter.push_layer(mode);
  let source = resolve_paint(walk.instance, source_paint)?;
  result = traverse_paint(&source, walk, child_levels);
  let Ok(()) = walk.painter.pop_layer_with_mode(mode);
  let Ok(()) = walk.painter.pop_layer_with_mode(CompositeMode::SrcOver);

  result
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
  fn collapsed_stops_only_extend_for_pad() {
    use super::{ColorStop, Extend, GradientSpace, StopMapping, normalize_stops};

    let mut stops = alloc::vec![ColorStop {
      offset: 0.25,
      palette_index: 7,
      alpha: 0.5
    }];
    for extend in [Extend::Repeat, Extend::Reflect] {
      let Ok(mapping) = normalize_stops(&mut stops, extend, GradientSpace::Distance);
      assert_eq!(mapping, StopMapping::Skip);
      assert_eq!(stops.len(), 1);
    }

    let Ok(mapping) = normalize_stops(&mut stops, Extend::Pad, GradientSpace::Distance);
    assert_eq!(mapping, StopMapping::Scale(0.25..0.25));
    let offsets: alloc::vec::Vec<_> = stops.iter().map(|stop| stop.offset).collect();
    assert_eq!(offsets, [0.0, 1.0]);
    assert!(stops.iter().all(|stop| stop.palette_index == 7));
  }

  #[test]
  fn sweep_reverses_the_colors_along_with_the_angles() {
    use super::{ColorStop, Extend, GradientSpace, StopMapping, normalize_stops, sweep_angles};

    let mut stops = alloc::vec![
      ColorStop {
        offset: 0.25,
        palette_index: 1,
        alpha: 1.0
      },
      ColorStop {
        offset: 0.75,
        palette_index: 2,
        alpha: 1.0
      },
    ];
    let Ok(mapping) = normalize_stops(&mut stops, Extend::Repeat, GradientSpace::Angle);
    assert_eq!(mapping, StopMapping::Scale(0.25..0.75));
    let Ok(angles) = sweep_angles(-1.0..1.0, 0.25..0.75, &mut stops);
    assert_eq!(angles, 90.0..270.0);
    let colors: alloc::vec::Vec<_> = stops
      .iter()
      .map(|stop| (stop.palette_index, stop.offset))
      .collect();
    assert_eq!(colors, [(2, 0.0), (1, 1.0)]);
  }

  #[test]
  fn a_leaf_needs_one_remaining_paint_level() -> Result<(), super::PaintError> {
    use super::{
      ColorStopVec, PaintDecycler, PaintError, ResolvedFill, ResolvedPaint, TraverseWalk,
      traverse_paint,
    };

    let font = FontRef::new(console_core_font_fixtures::COLRV0V1_VARIABLE)?;
    let colr = font.colr()?;
    let Ok(instance) = ColrInstance::new(colr, &[]);
    let mut walk = TraverseWalk {
      instance: &instance,
      painter: &mut NopPainter,
      decycler: &mut PaintDecycler::default(),
      resolved_stops: &mut ColorStopVec::default(),
    };
    let paint = ResolvedPaint::Fill(ResolvedFill::Solid {
      palette_index: 0,
      alpha: 1.0,
    });
    assert!(matches!(
      traverse_paint(&paint, &mut walk, 0),
      Err(PaintError::DepthLimitExceeded)
    ));

    traverse_paint(&paint, &mut walk, 1)
  }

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

    clipbox_test_with_test_data_expectations(&font, test_glyph_id, test_data_expectations)
  }

  #[cfg(test)]
  fn clipbox_test_with_test_data_expectations(
    font: &FontRef<'_>,
    test_glyph_id: GlyphId,
    test_data_expectations: [(&str, f32, BoundingBox<f32>); 5],
  ) -> Result<(), crate::outline::error::DrawError> {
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
