//! Direct rasterization for axis-aligned opaque panels and their borders.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use std::cmp::Ordering;
use std::num::NonZeroU32;

use console_core_geometry::{Bounds, Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, narrow_f32, toward_zero_u32, whole_u8};
use console_core_path_rasterizer::{Color, FloatRectangle};
use console_core_paths::HasSkewAnswer;
use console_core_shapes::{Edge, Line, Panel, Round, Shape};
use console_core_single_instruction_multiple_data::Simd;

use crate::opaque_cover::{self, OpaqueCover, Span};
use crate::raster::{self, Canvas, ClipBounds, ClipCoverage};
use crate::{FastPath, Frame};

pub(super) enum PanelPaint {
  Rendered,
  Fallback,
}

enum RoundedFill<'a> {
  Ground(&'a [ClipBounds]),
  Blend,
}

enum Coverage {
  Clear,
  Blend,
}

enum ClipDecision {
  Skip,
  Paint(ClipBounds),
  Fallback,
}

#[derive(Clone, Copy)]
struct HalfPoints(u32);

#[derive(Clone, Copy)]
struct PanelInset {
  inset: u32,
  radius_halves: HalfPoints,
}

#[derive(Clone, Copy)]
struct HorizontalSpan {
  edges: [f64; 2],
}

#[derive(Clone, Copy)]
struct RoundedBox {
  bounds: Bounds<f64>,
  radii: Size<f64>,
}

#[derive(Clone, Copy)]
struct ColumnRange {
  start: u32,
  end: u32,
}

#[derive(Clone, Copy)]
struct BorderBoxes {
  outer: RoundedBox,
  inner: RoundedBox,
}

#[derive(Clone, Copy)]
struct RowContext {
  width: u32,
  clip: ClipBounds,
  simd: Simd,
}

#[derive(Clone, Copy)]
struct FlatEdgePixel {
  column: u32,
  coverage: u8,
}

#[derive(Clone, Copy)]
struct ActiveFlatSpan {
  outer: ColumnRange,
  solid: ColumnRange,
  left_edge: Option<FlatEdgePixel>,
  right_edge: Option<FlatEdgePixel>,
}

#[derive(Clone, Copy)]
enum FlatSpanPlan {
  Empty,
  Active(ActiveFlatSpan),
}

#[derive(Clone, Copy)]
struct RowBands {
  row_start: u32,
  row_end: u32,
  flat_top: u32,
  flat_bottom: u32,
}

#[derive(Clone, Copy)]
struct SubScanline {
  row: u32,
  quarter: u8,
}

impl RoundedBox {
  fn span_at(&self, sample: SubScanline) -> Result<Option<HorizontalSpan>, Never> {
    let y = f64::from(sample.row) + (f64::from(sample.quarter) + 0.5) * 0.25;

    match (y.total_cmp(&self.bounds.y0), y.total_cmp(&self.bounds.y1)) {
      (Ordering::Greater, Ordering::Less) => {}
      _ => return Ok(None),
    }

    let top_end = self.bounds.y0 + self.radii.height;
    let bottom_start = self.bounds.y1 - self.radii.height;
    let dy = match (y.total_cmp(&top_end), y.total_cmp(&bottom_start)) {
      (Ordering::Less, _) => top_end - y,
      (_, Ordering::Greater) => y - bottom_start,
      _ => 0.0,
    };

    let inset = match (dy.total_cmp(&0.0), self.radii.height.total_cmp(&0.0)) {
      (Ordering::Greater, Ordering::Greater) => {
        let ratio = dy / self.radii.height;
        let under = (1.0 - ratio * ratio).max(0.0);
        self.radii.width * (1.0 - under.sqrt())
      }
      _ => 0.0,
    };

    let left = self.bounds.x0 + inset;
    let right = self.bounds.x1 - inset;

    Ok(match left.total_cmp(&right) {
      Ordering::Less => Some(HorizontalSpan {
        edges: [left, right],
      }),
      Ordering::Equal | Ordering::Greater => None,
    })
  }
}

pub(super) fn paint_ground(
  canvas: &mut Canvas<'_>,
  frame: Frame,
  panel: &Panel,
  origin: Point<i32>,
  fill: Color,
  above: &[Shape],
) -> Result<PanelPaint, Never> {
  let fits = match (panel.size.width, panel.size.height, &canvas.clip) {
    (1.., 1.., None) => (&panel.at, &panel.size) == (&origin, &frame.points),
    _ => false,
  };

  match FastPath::from(fits) {
    FastPath::Available => {}
    FastPath::Fallback => return Ok(PanelPaint::Fallback),
  }

  let Ok(skew) = canvas.transform.has_skew();

  match skew {
    HasSkewAnswer::No => {}
    HasSkewAnswer::Yes => return Ok(PanelPaint::Fallback),
  }

  paint_covered_boxes(canvas, panel, fill, above)
}

fn paint_covered_boxes(
  canvas: &mut Canvas<'_>,
  panel: &Panel,
  fill: Color,
  above: &[Shape],
) -> Result<PanelPaint, Never> {
  let Ok(width) = canvas.pixels.width();
  let Ok(height) = canvas.pixels.height();
  let full = ClipBounds {
    left: 0,
    top: 0,
    right: width,
    bottom: height,
  };
  let Ok(covered_boxes) = OpaqueCover::collect(Size { width, height }, canvas.transform, above);
  let Ok(covered) = covered_boxes.as_slice();
  let Ok(pixel) = opaque_pixel(fill);
  let Round(round) = panel.round;

  match round {
    0 => {
      let Ok(data) = canvas.pixels.data_mut();
      let pixels = data.as_chunks_mut::<4>().0;

      match NonZeroU32::new(width) {
        Some(stride) => {
          let Ok(()) = fill_visible_band(
            pixels,
            stride,
            Span {
              start: 0,
              end: height,
            },
            pixel,
            covered,
          );
        }
        None => {}
      }
    }
    _ => {
      let Ok(device_box) = device_panel_box(
        canvas.transform,
        panel,
        PanelInset {
          inset: 0,
          radius_halves: HalfPoints(round.within_limits_multiply(2)),
        },
      );
      let Ok(()) = fill_rounded(
        canvas,
        device_box,
        full,
        pixel,
        RoundedFill::Ground(covered),
      );
    }
  }

  finish_edge(canvas, panel, full)
}

pub(super) fn paint(
  canvas: &mut Canvas<'_>,
  panel: &Panel,
  fill: Color,
) -> Result<PanelPaint, Never> {
  match (panel.size.width, panel.size.height) {
    (0, _) | (_, 0) => return Ok(PanelPaint::Rendered),
    (1.., 1..) => {}
  }

  let Ok(skew) = canvas.transform.has_skew();

  match skew {
    HasSkewAnswer::No => {}
    HasSkewAnswer::Yes => return Ok(PanelPaint::Fallback),
  }

  paint_decide_clip(canvas, panel, fill)
}

fn paint_decide_clip(
  canvas: &mut Canvas<'_>,
  panel: &Panel,
  fill: Color,
) -> Result<PanelPaint, Never> {
  let Ok(decision) = decide_clip(canvas, panel);
  let clip = match decision {
    ClipDecision::Skip => return Ok(PanelPaint::Rendered),
    ClipDecision::Paint(bounds) => bounds,
    ClipDecision::Fallback => return Ok(PanelPaint::Fallback),
  };

  let Ok(pixel) = opaque_pixel(fill);
  let Round(round) = panel.round;
  let Ok(device_box) = device_panel_box(
    canvas.transform,
    panel,
    PanelInset {
      inset: 0,
      radius_halves: HalfPoints(round.within_limits_multiply(2)),
    },
  );
  let Ok(()) = fill_rounded(canvas, device_box, clip, pixel, RoundedFill::Blend);

  finish_edge(canvas, panel, clip)
}

pub(super) fn paint_line(
  canvas: &mut Canvas<'_>,
  line: &Line,
  ink: Color,
) -> Result<PanelPaint, Never> {
  match line.width {
    0 => return Ok(PanelPaint::Rendered),
    1.. => {}
  }

  let Ok(skew) = canvas.transform.has_skew();

  match skew {
    HasSkewAnswer::No => {}
    HasSkewAnswer::Yes => return Ok(PanelPaint::Fallback),
  }

  let axis_aligned = matches!(
    (line.from.x == line.to.x, line.from.y == line.to.y),
    (true, _) | (_, true)
  );

  match FastPath::from(axis_aligned) {
    FastPath::Available => {}
    FastPath::Fallback => return Ok(PanelPaint::Fallback),
  }

  paint_decide_clip_bounds(canvas, line, ink)
}

fn paint_decide_clip_bounds(
  canvas: &mut Canvas<'_>,
  line: &Line,
  ink: Color,
) -> Result<PanelPaint, Never> {
  let half = f64::from(line.width) * 0.5;
  let x_min = f64::from(line.from.x.min(line.to.x)) - half;
  let x_max = f64::from(line.from.x.max(line.to.x)) + half;
  let y_min = f64::from(line.from.y.min(line.to.y)) - half;
  let y_max = f64::from(line.from.y.max(line.to.y)) + half;
  let Ok(decision) = decide_clip_bounds(
    canvas,
    Bounds {
      x0: x_min,
      y0: y_min,
      x1: x_max,
      y1: y_max,
    },
  );
  let clip = match decision {
    ClipDecision::Skip => return Ok(PanelPaint::Rendered),
    ClipDecision::Paint(bounds) => bounds,
    ClipDecision::Fallback => return Ok(PanelPaint::Fallback),
  };

  let sx = f64::from(canvas.transform.sx);
  let sy = f64::from(canvas.transform.sy);
  let tx = f64::from(canvas.transform.tx);
  let ty = f64::from(canvas.transform.ty);
  let device_box = RoundedBox {
    bounds: Bounds {
      x0: x_min * sx + tx,
      y0: y_min * sy + ty,
      x1: x_max * sx + tx,
      y1: y_max * sy + ty,
    },
    radii: Size {
      width: half * sx,
      height: half * sy,
    },
  };
  let Ok(pixel) = opaque_pixel(ink);
  let Ok(()) = fill_rounded(canvas, device_box, clip, pixel, RoundedFill::Blend);

  Ok(PanelPaint::Rendered)
}

fn finish_edge(
  canvas: &mut Canvas<'_>,
  panel: &Panel,
  clip: ClipBounds,
) -> Result<PanelPaint, Never> {
  match panel.edge {
    Edge::None => Ok(PanelPaint::Rendered),
    Edge::Of { wide, color } => {
      let Ok(ink) = crate::color(color);

      match paint_edge(canvas, panel, wide, clip, ink) {
        Ok(PanelPaint::Rendered) => Ok(PanelPaint::Rendered),
        Ok(PanelPaint::Fallback) => {
          let Ok(width) = narrow_f32(f64::from(wide));
          let Ok(()) = crate::panel_path(canvas, panel, ink, Some(width));

          Ok(PanelPaint::Rendered)
        }
      }
    }
  }
}

fn decide_clip(canvas: &Canvas<'_>, panel: &Panel) -> Result<ClipDecision, Never> {
  let x0 = f64::from(panel.at.x);
  let y0 = f64::from(panel.at.y);

  decide_clip_bounds(
    canvas,
    Bounds {
      x0,
      y0,
      x1: x0 + f64::from(panel.size.width),
      y1: y0 + f64::from(panel.size.height),
    },
  )
}

fn decide_clip_bounds(canvas: &Canvas<'_>, logical: Bounds<f64>) -> Result<ClipDecision, Never> {
  let Ok(width) = canvas.pixels.width();
  let Ok(height) = canvas.pixels.height();
  let full = ClipBounds {
    left: 0,
    top: 0,
    right: width,
    bottom: height,
  };
  let clip = match canvas.clip.as_ref() {
    Some(clip) => clip,
    None => return Ok(ClipDecision::Paint(full)),
  };
  let Ok(left) = narrow_f32(logical.x0);
  let Ok(top) = narrow_f32(logical.y0);
  let Ok(right) = narrow_f32(logical.x1);
  let Ok(bottom) = narrow_f32(logical.y1);
  let Ok(bounds) = FloatRectangle::from_ltrb(left, top, right, bottom);
  let rect = match bounds {
    Some(rect) => rect,
    None => return Ok(ClipDecision::Fallback),
  };
  let Ok(coverage) = clip.coverage_for(rect, canvas.transform);

  decide_clip_bounds_with_coverage(full, clip, coverage)
}

fn decide_clip_bounds_with_coverage(
  full: ClipBounds,
  clip: &crate::raster::ClipMask,
  coverage: ClipCoverage,
) -> Result<ClipDecision, Never> {
  Ok(match coverage {
    ClipCoverage::Outside => ClipDecision::Skip,
    ClipCoverage::WithinOpaque => ClipDecision::Paint(full),
    ClipCoverage::NeedsMask => {
      let Ok(exact) = clip.exact_bounds();

      match exact {
        Some(exact_bounds) => ClipDecision::Paint(exact_bounds),
        None => ClipDecision::Fallback,
      }
    }
  })
}

fn paint_edge(
  canvas: &mut Canvas<'_>,
  panel: &Panel,
  wide: u32,
  clip: ClipBounds,
  ink: Color,
) -> Result<PanelPaint, Never> {
  let doubled = wide.within_limits_multiply(2);

  match (
    wide > 0,
    doubled.cmp(&panel.size.width),
    doubled.cmp(&panel.size.height),
  ) {
    (true, Ordering::Less, Ordering::Less) => {}
    _ => return Ok(PanelPaint::Fallback),
  }

  let Ok((round, outer_radius)) = paint_round(panel, wide);
  let inner_radius = match round {
    0 => HalfPoints(0),
    many => HalfPoints(many.within_limits_multiply(2).within_limits_subtract(wide)),
  };
  let Ok(outer) = device_panel_box(
    canvas.transform,
    panel,
    PanelInset {
      inset: 0,
      radius_halves: outer_radius,
    },
  );
  let Ok(inner) = device_panel_box(
    canvas.transform,
    panel,
    PanelInset {
      inset: wide,
      radius_halves: inner_radius,
    },
  );
  let Ok(pixel) = opaque_pixel(ink);
  let Ok(()) = stroke_rounded(canvas, BorderBoxes { outer, inner }, clip, pixel);

  Ok(PanelPaint::Rendered)
}

fn paint_round(panel: &Panel, wide: u32) -> Result<(u32, HalfPoints), Never> {
  let Round(round) = panel.round;
  let outer_radius = match round {
    0 => HalfPoints(0),
    many => HalfPoints(many.within_limits_multiply(2).within_limits_add(wide)),
  };
  Ok((round, outer_radius))
}

fn device_panel_box(
  transform: console_core_path_rasterizer::Transform,
  panel: &Panel,
  geometry: PanelInset,
) -> Result<RoundedBox, Never> {
  let sx = f64::from(transform.sx);
  let sy = f64::from(transform.sy);
  let tx = f64::from(transform.tx);
  let ty = f64::from(transform.ty);
  let inset = f64::from(geometry.inset);
  let width = (f64::from(panel.size.width) - inset * 2.0).max(0.0);
  let height = (f64::from(panel.size.height) - inset * 2.0).max(0.0);
  let radius = f64::from(geometry.radius_halves.0) * 0.5;
  let clamped = radius.max(0.0).min(width * 0.5).min(height * 0.5);
  let left = f64::from(panel.at.x) + inset;
  let top = f64::from(panel.at.y) + inset;

  Ok(RoundedBox {
    bounds: Bounds {
      x0: left * sx + tx,
      y0: top * sy + ty,
      x1: (left + width) * sx + tx,
      y1: (top + height) * sy + ty,
    },
    radii: Size {
      width: clamped * sx,
      height: clamped * sy,
    },
  })
}

fn opaque_pixel(color: Color) -> Result<[u8; 4], Never> {
  let Ok(bytes) = color.to_color_u8();

  raster::buffer_pixel(bytes)
}

fn clamp_bounds(bounds: Bounds<f64>, limit: Size<u32>) -> Result<ClipBounds, Never> {
  let Ok(left) = toward_zero_u32(bounds.x0.clamp(0.0, f64::from(limit.width)));
  let Ok(top) = toward_zero_u32(bounds.y0.clamp(0.0, f64::from(limit.height)));
  let Ok(right) = toward_zero_u32(bounds.x1.clamp(0.0, f64::from(limit.width)));
  let Ok(bottom) = toward_zero_u32(bounds.y1.clamp(0.0, f64::from(limit.height)));

  Ok(ClipBounds {
    left: left.min(limit.width),
    top: top.min(limit.height),
    right: right.min(limit.width),
    bottom: bottom.min(limit.height),
  })
}

fn clamped_span_columns(
  span: HorizontalSpan,
  clip: ClipBounds,
) -> Result<[ColumnRange; 2], Never> {
  let [left, right] = span.edges;
  let limit = Size {
    width: clip.right,
    height: clip.right,
  };
  let Ok(outer) = clamp_bounds(
    Bounds {
      x0: left.floor(),
      y0: 0.0,
      x1: right.ceil(),
      y1: 0.0,
    },
    limit,
  );
  let Ok(solid) = clamp_bounds(
    Bounds {
      x0: left.ceil(),
      y0: 0.0,
      x1: right.floor(),
      y1: 0.0,
    },
    limit,
  );

  Ok([
    ColumnRange {
      start: outer.left.max(clip.left).min(clip.right),
      end: outer.right.max(clip.left).min(clip.right),
    },
    ColumnRange {
      start: solid.left.max(clip.left).min(clip.right),
      end: solid.right.max(clip.left).min(clip.right),
    },
  ])
}

#[derive(Clone, Copy)]
struct VerticalExtents {
  outer: HorizontalSpan,
  flat: HorizontalSpan,
}

fn row_bands(extents: VerticalExtents, height: u32, clip: ClipBounds) -> Result<RowBands, Never> {
  let [top, bottom] = extents.outer.edges;
  let [flat_y0, flat_y1] = extents.flat.edges;
  let limit = Size {
    width: height,
    height,
  };
  let Ok(outer) = clamp_bounds(
    Bounds {
      x0: top.floor(),
      y0: flat_y0.ceil(),
      x1: bottom.ceil(),
      y1: flat_y1.floor(),
    },
    limit,
  );
  let row_start = outer.left.max(clip.top).min(clip.bottom);
  let row_end = outer.right.max(row_start).min(clip.bottom);
  let flat_top = outer.top.clamp(row_start, row_end);
  let flat_bottom = outer.bottom.clamp(flat_top, row_end);

  Ok(RowBands {
    row_start,
    row_end,
    flat_top,
    flat_bottom,
  })
}

fn fill_visible_band(
  pixels: &mut [[u8; 4]],
  stride: NonZeroU32,
  band: Span,
  pixel: [u8; 4],
  covered: &[ClipBounds],
) -> Result<(), Never> {
  match band.start.cmp(&band.end) {
    Ordering::Less => {}
    Ordering::Equal | Ordering::Greater => return Ok(()),
  }

  let width = stride.get();

  match covered {
    [] => return fill_contiguous_rows(pixels, width, band, pixel),
    [_, ..] => {}
  }

  let Ok(breakpoints) = opaque_cover::y_breakpoints(band, covered);
  let Ok(ys) = breakpoints.as_slice();

  fill_visible_band_with_ys(pixels, pixel, covered, width, ys)
}

fn fill_visible_band_with_ys(
  pixels: &mut [[u8; 4]],
  pixel: [u8; 4],
  covered: &[ClipBounds],
  width: u32,
  ys: &[u32],
) -> Result<(), Never> {
  for pair in ys.windows(2) {
    let [y0, y1] = match pair {
      [y0, y1] => [*y0, *y1],
      _ => continue,
    };
    let sub_band = Span { start: y0, end: y1 };
    let Ok((active, count)) = opaque_cover::active_x_spans(sub_band, covered);
    let Ok(active_len) = index(count);
    let blocked = match active.get(..active_len) {
      Some(slice) => slice,
      None => &[],
    };
    let Ok(visible) = opaque_cover::visible_spans(
      Span {
        start: 0,
        end: width,
      },
      blocked,
    );
    let Ok(spans) = visible.as_slice();
    let Ok(()) = fill_band_spans(pixels, width, sub_band, spans, pixel);
  }

  Ok(())
}

fn fill_contiguous_rows(
  pixels: &mut [[u8; 4]],
  width: u32,
  band: Span,
  pixel: [u8; 4],
) -> Result<(), Never> {
  let Ok(start) = index(u64::from(band.start).within_limits_multiply(u64::from(width)));
  let Ok(end) = index(u64::from(band.end).within_limits_multiply(u64::from(width)));

  match pixels.get_mut(start..end) {
    Some(slice) => slice.fill(pixel),
    None => {}
  }

  Ok(())
}

fn fill_row_spans(row: &mut [[u8; 4]], spans: &[Span], pixel: [u8; 4]) -> Result<(), Never> {
  for span in spans {
    let Ok(from) = index(span.start);
    let Ok(to) = index(span.end);

    match row.get_mut(from..to) {
      Some(segment) => segment.fill(pixel),
      None => {}
    }
  }

  Ok(())
}

fn fill_band_spans(
  pixels: &mut [[u8; 4]],
  width: u32,
  band: Span,
  spans: &[Span],
  pixel: [u8; 4],
) -> Result<(), Never> {
  match spans {
    [] => return Ok(()),
    [only] => match (only.start, only.end.cmp(&width)) {
      (0, Ordering::Equal) => return fill_contiguous_rows(pixels, width, band, pixel),
      _ => {}
    },
    [_, _, ..] => {}
  }

  fill_band_spans_row_len(pixels, width, band, spans, pixel)
}

fn fill_band_spans_row_len(
  pixels: &mut [[u8; 4]],
  width: u32,
  band: Span,
  spans: &[Span],
  pixel: [u8; 4],
) -> Result<(), Never> {
  let Ok(row_len) = index(width);
  let Ok(start) = index(u64::from(band.start).within_limits_multiply(u64::from(width)));
  let Ok(end) = index(u64::from(band.end).within_limits_multiply(u64::from(width)));

  match pixels.get_mut(start..end) {
    Some(slice) => {
      for row in slice.chunks_exact_mut(row_len.max(1)) {
        let Ok(()) = fill_row_spans(row, spans, pixel);
      }
    }
    None => {}
  }

  Ok(())
}

fn fill_rounded(
  canvas: &mut Canvas<'_>,
  shape: RoundedBox,
  clip: ClipBounds,
  pixel: [u8; 4],
  mode: RoundedFill<'_>,
) -> Result<(), Never> {
  let Ok(width) = canvas.pixels.width();
  let Ok(height) = canvas.pixels.height();
  let stride = match (
    NonZeroU32::new(width),
    height,
    clip.left < clip.right,
    clip.top < clip.bottom,
  ) {
    (Some(stride), 1.., true, true) => stride,
    _ => return Ok(()),
  };

  let Ok(bands) = row_bands(
    VerticalExtents {
      outer: HorizontalSpan {
        edges: [shape.bounds.y0, shape.bounds.y1],
      },
      flat: HorizontalSpan {
        edges: [
          shape.bounds.y0 + shape.radii.height,
          shape.bounds.y1 - shape.radii.height,
        ],
      },
    },
    height,
    clip,
  );
  let Ok(simd) = Simd::detected();
  let context = RowContext { width, clip, simd };
  let Ok(data) = canvas.pixels.data_mut();
  let pixels = data.as_chunks_mut::<4>().0;

  match mode {
    RoundedFill::Ground(covered) => {
      fill_cleared_rows(pixels, stride, context, bands, shape, pixel, covered)
    }
    RoundedFill::Blend => fill_blended_rows(pixels, stride, context, bands, shape, pixel),
  }
}

struct ClearedRowSpec<'a> {
  bands: RowBands,
  shape: RoundedBox,
  flat_plan: &'a FlatSpanPlan,
  full_width: FastPath,
}

fn fill_cleared_rows(
  pixels: &mut [[u8; 4]],
  stride: NonZeroU32,
  context: RowContext,
  bands: RowBands,
  shape: RoundedBox,
  pixel: [u8; 4],
  occluded: &[ClipBounds],
) -> Result<(), Never> {
  let full_width = match FastPath::from(shape.bounds.x0.total_cmp(&0.0) != Ordering::Greater) {
    FastPath::Available => {
      FastPath::from(shape.bounds.x1.total_cmp(&f64::from(context.width)) != Ordering::Less)
    }
    FastPath::Fallback => FastPath::Fallback,
  };
  let Ok(row_len) = index(stride.get());
  let Ok(flat_plan) = plan_flat_span(
    HorizontalSpan {
      edges: [shape.bounds.x0, shape.bounds.x1],
    },
    context.clip,
  );
  let spec = ClearedRowSpec {
    bands,
    shape,
    flat_plan: &flat_plan,
    full_width,
  };

  match (&spec.full_width, bands.flat_top.cmp(&bands.flat_bottom)) {
    (FastPath::Available, Ordering::Less) => {
      let Ok(flat_start) =
        index(u64::from(bands.flat_top).within_limits_multiply(u64::from(stride.get())));
      let Ok(flat_end) =
        index(u64::from(bands.flat_bottom).within_limits_multiply(u64::from(stride.get())));

      match pixels.get_mut(..flat_start) {
        Some(top_pixels) => {
          for (row_index, row) in top_pixels.chunks_exact_mut(row_len.max(1)).enumerate() {
            let Ok(py) = fitted::<_, u32>(row_index);
            let Ok(()) = fill_one_cleared_row(row, py, context, &spec, pixel);
          }
        }
        None => {}
      }

      let Ok(()) = fill_visible_band(
        pixels,
        stride,
        Span {
          start: bands.flat_top,
          end: bands.flat_bottom,
        },
        pixel,
        occluded,
      );

      match pixels.get_mut(flat_end..) {
        Some(bottom_pixels) => {
          for (offset, row) in bottom_pixels.chunks_exact_mut(row_len.max(1)).enumerate() {
            let Ok(delta) = fitted::<_, u32>(offset);
            let py = bands.flat_bottom.within_limits_add(delta);
            let Ok(()) = fill_one_cleared_row(row, py, context, &spec, pixel);
          }
        }
        None => {}
      }

      return Ok(());
    }
    _ => {}
  }

  for (row_index, row) in pixels.chunks_exact_mut(row_len.max(1)).enumerate() {
    let Ok(py) = fitted::<_, u32>(row_index);
    let Ok(()) = fill_one_cleared_row(row, py, context, &spec, pixel);
  }

  Ok(())
}

fn fill_one_cleared_row(
  row: &mut [[u8; 4]],
  py: u32,
  context: RowContext,
  spec: &ClearedRowSpec<'_>,
  pixel: [u8; 4],
) -> Result<(), Never> {
  let inside_flat = (spec.bands.flat_top..spec.bands.flat_bottom).contains(&py);

  match FastPath::from(inside_flat) {
    FastPath::Available => match spec.full_width {
      FastPath::Available => {
        row.fill(pixel);
        Ok(())
      }
      FastPath::Fallback => paint_planned_flat_row(row, spec.flat_plan, pixel, Coverage::Clear),
    },
    FastPath::Fallback => fill_one_cleared_row_for_fallback(row, py, context, spec, pixel),
  }
}

fn fill_one_cleared_row_for_fallback(
  row: &mut [[u8; 4]],
  py: u32,
  context: RowContext,
  spec: &ClearedRowSpec<'_>,
  pixel: [u8; 4],
) -> Result<(), Never> {
  let inside_shape = (spec.bands.row_start..spec.bands.row_end).contains(&py);

  match FastPath::from(inside_shape) {
    FastPath::Available => paint_curved_row(row, context, py, spec.shape, pixel, Coverage::Clear),
    FastPath::Fallback => {
      row.fill([0, 0, 0, 0]);
      Ok(())
    }
  }
}

fn fill_blended_rows(
  pixels: &mut [[u8; 4]],
  stride: NonZeroU32,
  context: RowContext,
  bands: RowBands,
  shape: RoundedBox,
  pixel: [u8; 4],
) -> Result<(), Never> {
  let Ok(row_len) = index(stride.get());
  let flat_top = bands.flat_top.clamp(bands.row_start, bands.row_end);
  let flat_bottom = bands.flat_bottom.clamp(flat_top, bands.row_end);

  let Ok(top_start) =
    index(u64::from(bands.row_start).within_limits_multiply(u64::from(stride.get())));
  let Ok(top_end) = index(u64::from(flat_top).within_limits_multiply(u64::from(stride.get())));

  match pixels.get_mut(top_start..top_end) {
    Some(slice) => {
      for (offset, row) in slice.chunks_exact_mut(row_len.max(1)).enumerate() {
        let Ok(delta) = fitted::<_, u32>(offset);
        let py = bands.row_start.within_limits_add(delta);
        let Ok(()) = paint_curved_row(row, context, py, shape, pixel, Coverage::Blend);
      }
    }
    None => {}
  }

  let Ok(flat_plan) = plan_flat_span(
    HorizontalSpan {
      edges: [shape.bounds.x0, shape.bounds.x1],
    },
    context.clip,
  );
  let Ok(flat_start) = index(u64::from(flat_top).within_limits_multiply(u64::from(stride.get())));
  let Ok(flat_end) =
    index(u64::from(flat_bottom).within_limits_multiply(u64::from(stride.get())));

  match pixels.get_mut(flat_start..flat_end) {
    Some(slice) => {
      for row in slice.chunks_exact_mut(row_len.max(1)) {
        let Ok(()) = paint_planned_flat_row(row, &flat_plan, pixel, Coverage::Blend);
      }
    }
    None => {}
  }

  let Ok(bot_start) =
    index(u64::from(flat_bottom).within_limits_multiply(u64::from(stride.get())));
  let Ok(bot_end) =
    index(u64::from(bands.row_end).within_limits_multiply(u64::from(stride.get())));

  match pixels.get_mut(bot_start..bot_end) {
    Some(slice) => {
      for (offset, row) in slice.chunks_exact_mut(row_len.max(1)).enumerate() {
        let Ok(delta) = fitted::<_, u32>(offset);
        let py = flat_bottom.within_limits_add(delta);
        let Ok(()) = paint_curved_row(row, context, py, shape, pixel, Coverage::Blend);
      }
    }
    None => {}
  }

  Ok(())
}

fn stroke_rounded(
  canvas: &mut Canvas<'_>,
  boxes: BorderBoxes,
  clip: ClipBounds,
  pixel: [u8; 4],
) -> Result<(), Never> {
  let BorderBoxes { outer, inner } = boxes;
  let Ok(width) = canvas.pixels.width();
  let Ok(height) = canvas.pixels.height();
  let stride = match NonZeroU32::new(width) {
    Some(stride) => stride,
    None => return Ok(()),
  };

  match (height, clip.left < clip.right, clip.top < clip.bottom) {
    (1.., true, true) => {}
    _ => return Ok(()),
  }

  let flat_y0 = (outer.bounds.y0 + outer.radii.height).max(inner.bounds.y0 + inner.radii.height);
  let flat_y1 = (outer.bounds.y1 - outer.radii.height).min(inner.bounds.y1 - inner.radii.height);
  let Ok(bands) = row_bands(
    VerticalExtents {
      outer: HorizontalSpan {
        edges: [outer.bounds.y0, outer.bounds.y1],
      },
      flat: HorizontalSpan {
        edges: [flat_y0, flat_y1],
      },
    },
    height,
    clip,
  );
  let Ok(simd) = Simd::detected();
  let context = RowContext { width, clip, simd };
  let Ok(data) = canvas.pixels.data_mut();
  let pixels = data.as_chunks_mut::<4>().0;
  let Ok(row_len) = index(stride.get());
  let flat_top = bands.flat_top.clamp(bands.row_start, bands.row_end);
  let flat_bottom = bands.flat_bottom.clamp(flat_top, bands.row_end);

  let Ok(top_start) =
    index(u64::from(bands.row_start).within_limits_multiply(u64::from(stride.get())));
  let Ok(top_end) = index(u64::from(flat_top).within_limits_multiply(u64::from(stride.get())));

  match pixels.get_mut(top_start..top_end) {
    Some(slice) => {
      for (offset, row) in slice.chunks_exact_mut(row_len.max(1)).enumerate() {
        let Ok(delta) = fitted::<_, u32>(offset);
        let py = bands.row_start.within_limits_add(delta);
        let Ok(()) = paint_stroke_curved_row(row, context, py, boxes, pixel);
      }
    }
    None => {}
  }

  let Ok(left_plan) = plan_flat_span(
    HorizontalSpan {
      edges: [outer.bounds.x0, inner.bounds.x0],
    },
    context.clip,
  );
  let Ok(right_plan) = plan_flat_span(
    HorizontalSpan {
      edges: [inner.bounds.x1, outer.bounds.x1],
    },
    context.clip,
  );
  let Ok(flat_start) = index(u64::from(flat_top).within_limits_multiply(u64::from(stride.get())));
  let Ok(flat_end) =
    index(u64::from(flat_bottom).within_limits_multiply(u64::from(stride.get())));

  match pixels.get_mut(flat_start..flat_end) {
    Some(slice) => {
      for row in slice.chunks_exact_mut(row_len.max(1)) {
        let Ok(()) = paint_planned_flat_row(row, &left_plan, pixel, Coverage::Blend);
        let Ok(()) = paint_planned_flat_row(row, &right_plan, pixel, Coverage::Blend);
      }
    }
    None => {}
  }

  let Ok(bot_start) =
    index(u64::from(flat_bottom).within_limits_multiply(u64::from(stride.get())));
  let Ok(bot_end) =
    index(u64::from(bands.row_end).within_limits_multiply(u64::from(stride.get())));

  match pixels.get_mut(bot_start..bot_end) {
    Some(slice) => {
      for (offset, row) in slice.chunks_exact_mut(row_len.max(1)).enumerate() {
        let Ok(delta) = fitted::<_, u32>(offset);
        let py = flat_bottom.within_limits_add(delta);
        let Ok(()) = paint_stroke_curved_row(row, context, py, boxes, pixel);
      }
    }
    None => {}
  }

  Ok(())
}

fn edge_coverage(px: u32, span: HorizontalSpan) -> Result<u8, Never> {
  let [span_left, span_right] = span.edges;
  let left = f64::from(px);
  let overlap = (span_right.min(left + 1.0) - span_left.max(left)).max(0.0);

  whole_u8(overlap.clamp(0.0, 1.0) * 255.0)
}

fn plan_flat_span(span: HorizontalSpan, clip: ClipBounds) -> Result<FlatSpanPlan, Never> {
  let [left, right] = span.edges;

  match left.total_cmp(&right) {
    Ordering::Less => {}
    Ordering::Equal | Ordering::Greater => return Ok(FlatSpanPlan::Empty),
  }

  let Ok([outer, solid]) = clamped_span_columns(span, clip);
  let left_end = solid.start.min(outer.end);
  let Ok(left_edge) = plan_flat_span_left_edge(span, outer, left_end);
  let right_start = solid.end.max(left_end);
  let right_edge = match right_start.cmp(&outer.end) {
    Ordering::Less => {
      let Ok(coverage) = edge_coverage(right_start, span);

      Some(FlatEdgePixel {
        column: right_start,
        coverage,
      })
    }
    Ordering::Equal | Ordering::Greater => None,
  };

  Ok(FlatSpanPlan::Active(ActiveFlatSpan {
    outer,
    solid,
    left_edge,
    right_edge,
  }))
}

fn plan_flat_span_left_edge(
  span: HorizontalSpan,
  outer: ColumnRange,
  left_end: u32,
) -> Result<Option<FlatEdgePixel>, Never> {
  Ok(match outer.start.cmp(&left_end) {
    Ordering::Less => {
      let Ok(coverage) = edge_coverage(outer.start, span);

      Some(FlatEdgePixel {
        column: outer.start,
        coverage,
      })
    }
    Ordering::Equal | Ordering::Greater => None,
  })
}

fn paint_planned_flat_row(
  row: &mut [[u8; 4]],
  plan: &FlatSpanPlan,
  pixel: [u8; 4],
  mode: Coverage,
) -> Result<(), Never> {
  let active = match *plan {
    FlatSpanPlan::Empty => {
      match mode {
        Coverage::Clear => row.fill([0, 0, 0, 0]),
        Coverage::Blend => {}
      }

      return Ok(());
    }
    FlatSpanPlan::Active(active) => active,
  };
  let Ok(()) = clear_outside(row, active.outer, &mode);
  let Ok(()) = fill_solid_range(row, active.solid, pixel);

  let Ok(()) = paint_flat_edge(row, pixel, &mode, active.left_edge);

  paint_flat_edge(row, pixel, &mode, active.right_edge)
}

fn paint_flat_edge(
  row: &mut [[u8; 4]],
  pixel: [u8; 4],
  mode: &Coverage,
  edge: Option<FlatEdgePixel>,
) -> Result<(), Never> {
  match edge {
    Some(FlatEdgePixel { column, coverage }) => {
      let Ok(at) = index(column);

      match row.get_mut(at) {
        Some(target) => {
          let Ok(()) = write_pixel(target, pixel, coverage, mode);
        }
        None => {}
      }
    }
    None => {}
  }

  Ok(())
}

fn clear_outside(
  row: &mut [[u8; 4]],
  columns: ColumnRange,
  mode: &Coverage,
) -> Result<(), Never> {
  match mode {
    Coverage::Clear => {
      let Ok(before_end) = index(columns.start);

      match row.get_mut(..before_end) {
        Some(before) => before.fill([0, 0, 0, 0]),
        None => {}
      }

      let Ok(()) = clear_outside_after_start(row, columns);
    }
    Coverage::Blend => {}
  }

  Ok(())
}

fn clear_outside_after_start(row: &mut [[u8; 4]], columns: ColumnRange) -> Result<(), Never> {
  let Ok(after_start) = index(columns.end);

  match row.get_mut(after_start..) {
    Some(after) => after.fill([0, 0, 0, 0]),
    None => {}
  }

  Ok(())
}

fn fill_solid_range(
  row: &mut [[u8; 4]],
  columns: ColumnRange,
  pixel: [u8; 4],
) -> Result<(), Never> {
  match columns.start.cmp(&columns.end) {
    Ordering::Less => {
      let Ok(from) = index(columns.start);
      let Ok(to) = index(columns.end);

      match row.get_mut(from..to) {
        Some(middle) => middle.fill(pixel),
        None => {}
      }
    }
    Ordering::Equal | Ordering::Greater => {}
  }

  Ok(())
}

fn paint_curved_row(
  row: &mut [[u8; 4]],
  context: RowContext,
  py: u32,
  shape: RoundedBox,
  pixel: [u8; 4],
  mode: Coverage,
) -> Result<(), Never> {
  let spans = [0u8, 1, 2, 3].map(|quarter| {
    let Ok(span) = shape.span_at(SubScanline { row: py, quarter });
    span
  });

  paint_sampled_spans(row, context, spans, pixel, mode)
}

fn split_stroke_spans(
  outer_spans: [Option<HorizontalSpan>; 4],
  inner_spans: [Option<HorizontalSpan>; 4],
) -> Result<[[Option<HorizontalSpan>; 4]; 2], Never> {
  let mut left_spans = [None; 4];
  let mut right_spans = [None; 4];

  for (slot, (out_span, in_span)) in outer_spans.into_iter().zip(inner_spans).enumerate() {
    let (out_s, in_s) = match (out_span, in_span) {
      (Some(out_s), Some(in_s)) => (out_s, in_s),
      _ => continue,
    };
    let [out_left, out_right] = out_s.edges;
    let [in_left, in_right] = in_s.edges;
    let left_part = match out_left.total_cmp(&in_left) {
      Ordering::Less => Some(HorizontalSpan {
        edges: [out_left, in_left],
      }),
      Ordering::Equal | Ordering::Greater => None,
    };
    let right_part = match in_right.total_cmp(&out_right) {
      Ordering::Less => Some(HorizontalSpan {
        edges: [in_right, out_right],
      }),
      Ordering::Equal | Ordering::Greater => None,
    };

    match left_spans.get_mut(slot) {
      Some(cell) => *cell = left_part,
      None => {}
    }

    match right_spans.get_mut(slot) {
      Some(cell) => *cell = right_part,
      None => {}
    }
  }

  Ok([left_spans, right_spans])
}

fn paint_stroke_curved_row(
  row: &mut [[u8; 4]],
  context: RowContext,
  py: u32,
  boxes: BorderBoxes,
  pixel: [u8; 4],
) -> Result<(), Never> {
  let BorderBoxes { outer, inner } = boxes;
  let outer_spans = [0u8, 1, 2, 3].map(|quarter| {
    let Ok(span) = outer.span_at(SubScanline { row: py, quarter });
    span
  });
  let inner_spans = [0u8, 1, 2, 3].map(|quarter| {
    let Ok(span) = inner.span_at(SubScanline { row: py, quarter });
    span
  });
  let inner_count = inner_spans
    .into_iter()
    .flatten()
    .fold(0u8, |acc, _| acc.within_limits_add(1));

  match inner_count {
    0 => paint_sampled_spans(row, context, outer_spans, pixel, Coverage::Blend),
    4 => {
      let Ok([left_spans, right_spans]) = split_stroke_spans(outer_spans, inner_spans);
      let Ok(()) = paint_sampled_spans(row, context, left_spans, pixel, Coverage::Blend);
      paint_sampled_spans(row, context, right_spans, pixel, Coverage::Blend)
    }
    _ => paint_stroke_transition_row(row, context, outer_spans, inner_spans, pixel),
  }
}

fn paint_stroke_transition_pixel(
  row: &mut [[u8; 4]],
  px: u32,
  outer_spans: [Option<HorizontalSpan>; 4],
  inner_spans: [Option<HorizontalSpan>; 4],
  pixel: [u8; 4],
) -> Result<(), Never> {
  let left = f64::from(px);
  let right = left + 1.0;
  let mut sum = 0.0_f64;

  for (out_span, in_span) in outer_spans.into_iter().zip(inner_spans) {
    let out_overlap = match out_span {
      Some(HorizontalSpan {
        edges: [span_left, span_right],
      }) => (span_right.min(right) - span_left.max(left)).max(0.0),
      None => 0.0,
    };
    let in_overlap = match in_span {
      Some(HorizontalSpan {
        edges: [span_left, span_right],
      }) => (span_right.min(right) - span_left.max(left)).max(0.0),
      None => 0.0,
    };
    sum += (out_overlap - in_overlap).max(0.0);
  }

  let Ok(cov) = whole_u8((sum * 0.25).clamp(0.0, 1.0) * 255.0);
  paint_cov(row, px, pixel, cov)
}

fn paint_cov(row: &mut [[u8; 4]], px: u32, pixel: [u8; 4], cov: u8) -> Result<(), Never> {
  let Ok(at) = index(px);

  match row.get_mut(at) {
    Some(target) => blend_over(target, pixel, cov),
    None => Ok(()),
  }
}

fn fill_transition_middle(
  simd: Simd,
  row: &mut [[u8; 4]],
  range: ColumnRange,
  outer_spans: [Option<HorizontalSpan>; 4],
  inner_spans: [Option<HorizontalSpan>; 4],
  pixel: [u8; 4],
) -> Result<(), Never> {
  let Ok(net_active) = fill_transition_middle_net_active(outer_spans, inner_spans);

  match net_active {
    0 => Ok(()),
    4 => fill_solid_range(row, range, pixel),
    count => {
      let Ok(cov) = whole_u8(f64::from(count) * (255.0 / 4.0));
      let Ok(from) = index(range.start);
      let Ok(to) = index(range.end);

      match row.get_mut(from..to) {
        Some(middle) => blend_constant_span(simd, middle, pixel, cov),
        None => Ok(()),
      }
    }
  }
}

fn fill_transition_middle_net_active(
  outer_spans: [Option<HorizontalSpan>; 4],
  inner_spans: [Option<HorizontalSpan>; 4],
) -> Result<u8, Never> {
  let mut net_active = 0u8;

  for (out_span, in_span) in outer_spans.into_iter().zip(inner_spans) {
    match (out_span, in_span) {
      (Some(_), None) => net_active = net_active.within_limits_add(1),
      _ => {}
    }
  }

  Ok(net_active)
}

fn paint_stroke_transition_row(
  row: &mut [[u8; 4]],
  context: RowContext,
  outer_spans: [Option<HorizontalSpan>; 4],
  inner_spans: [Option<HorizontalSpan>; 4],
  pixel: [u8; 4],
) -> Result<(), Never> {
  let Ok(outer_summary) = summarize_spans(outer_spans);

  match outer_summary.active {
    0 => return Ok(()),
    _ => {}
  }

  let Ok([outer_cols, _]) = clamped_span_columns(outer_summary.outer, context.clip);
  let Ok([_, outer_solid]) = clamped_span_columns(outer_summary.inner, context.clip);
  let Ok(inner_summary) = summarize_spans(inner_spans);
  let Ok([_, inner_solid]) = clamped_span_columns(inner_summary.inner, context.clip);
  let mid_start = outer_solid
    .start
    .max(inner_solid.start)
    .clamp(outer_cols.start, outer_cols.end);
  let mid_end = outer_solid
    .end
    .min(inner_solid.end)
    .clamp(mid_start, outer_cols.end);

  match mid_start.cmp(&mid_end) {
    Ordering::Less => {
      let Ok(()) = fill_transition_middle(
        context.simd,
        row,
        ColumnRange {
          start: mid_start,
          end: mid_end,
        },
        outer_spans,
        inner_spans,
        pixel,
      );

      for px in outer_cols.start..mid_start {
        let Ok(()) = paint_stroke_transition_pixel(row, px, outer_spans, inner_spans, pixel);
      }

      for px in mid_end..outer_cols.end {
        let Ok(()) = paint_stroke_transition_pixel(row, px, outer_spans, inner_spans, pixel);
      }

      return Ok(());
    }
    Ordering::Equal | Ordering::Greater => {}
  }

  for px in outer_cols.start..outer_cols.end {
    let Ok(()) = paint_stroke_transition_pixel(row, px, outer_spans, inner_spans, pixel);
  }

  Ok(())
}

struct SpanSummary {
  active: u8,
  outer: HorizontalSpan,
  inner: HorizontalSpan,
}

fn summarize_spans(spans: [Option<HorizontalSpan>; 4]) -> Result<SpanSummary, Never> {
  let mut active = 0u8;
  let mut min_left = f64::INFINITY;
  let mut max_left = f64::NEG_INFINITY;
  let mut min_right = f64::INFINITY;
  let mut max_right = f64::NEG_INFINITY;

  for span in spans {
    match span {
      Some(HorizontalSpan {
        edges: [left, right],
      }) => {
        active = active.within_limits_add(1);
        min_left = min_left.min(left);
        max_left = max_left.max(left);
        min_right = min_right.min(right);
        max_right = max_right.max(right);
      }
      None => {}
    }
  }

  Ok(SpanSummary {
    active,
    outer: HorizontalSpan {
      edges: [min_left, max_right],
    },
    inner: HorizontalSpan {
      edges: [max_left, min_right],
    },
  })
}

fn paint_sampled_spans(
  row: &mut [[u8; 4]],
  context: RowContext,
  spans: [Option<HorizontalSpan>; 4],
  pixel: [u8; 4],
  mode: Coverage,
) -> Result<(), Never> {
  let Ok(summary) = summarize_spans(spans);

  match summary.active {
    0 => {
      match mode {
        Coverage::Clear => row.fill([0, 0, 0, 0]),
        Coverage::Blend => {}
      }

      return Ok(());
    }
    _ => {}
  }

  let Ok([outer, _]) = clamped_span_columns(summary.outer, context.clip);
  let Ok([_, inner]) = clamped_span_columns(summary.inner, context.clip);
  let solid_start = inner.start.clamp(outer.start, outer.end);
  let solid_end = inner.end.clamp(solid_start, outer.end);
  let Ok(()) = clear_outside(row, outer, &mode);
  let Ok(()) = fill_sampled_interior(
    context.simd,
    row,
    ColumnRange {
      start: solid_start,
      end: solid_end,
    },
    summary.active,
    pixel,
    &mode,
  );

  for px in outer.start..solid_start {
    let Ok(()) = paint_sampled_pixel(row, px, spans, pixel, &mode);
  }

  for px in solid_end..outer.end {
    let Ok(()) = paint_sampled_pixel(row, px, spans, pixel, &mode);
  }

  Ok(())
}

fn blend_constant_span(
  simd: Simd,
  span: &mut [[u8; 4]],
  pixel: [u8; 4],
  coverage: u8,
) -> Result<(), Never> {
  match coverage {
    0 => return Ok(()),
    255 => {
      span.fill(pixel);
      return Ok(());
    }
    _ => {}
  }

  blend_constant_span_source_over_solid_bgra(simd, span, pixel, coverage)
}

fn blend_constant_span_source_over_solid_bgra(
  simd: Simd,
  span: &mut [[u8; 4]],
  pixel: [u8; 4],
  coverage: u8,
) -> Result<(), Never> {
  let Ok(written) = simd.source_over_solid_bgra(pixel, coverage, span);
  let Ok(at) = index(written);

  match span.get_mut(at..) {
    Some(tail) => {
      for target in tail {
        let Ok(()) = blend_over(target, pixel, coverage);
      }
    }
    None => {}
  }

  Ok(())
}

fn fill_sampled_interior(
  simd: Simd,
  row: &mut [[u8; 4]],
  columns: ColumnRange,
  active: u8,
  pixel: [u8; 4],
  mode: &Coverage,
) -> Result<(), Never> {
  match columns.start.cmp(&columns.end) {
    Ordering::Less => {}
    Ordering::Equal | Ordering::Greater => return Ok(()),
  }

  let Ok(start) = index(columns.start);
  let Ok(end) = index(columns.end);
  let middle = match row.get_mut(start..end) {
    Some(middle) => middle,
    None => return Ok(()),
  };

  fill_sampled_interior_with_middle(simd, active, pixel, mode, middle)
}

fn fill_sampled_interior_with_middle(
  simd: Simd,
  active: u8,
  pixel: [u8; 4],
  mode: &Coverage,
  middle: &mut [[u8; 4]],
) -> Result<(), Never> {
  match active {
    4 => {
      middle.fill(pixel);
      Ok(())
    }
    count => {
      let Ok(cov) = whole_u8(f64::from(count) * (255.0 / 4.0));

      match mode {
        Coverage::Clear => {
          let Ok(tinted) = premultiply_coverage(pixel, cov);
          middle.fill(tinted);
          Ok(())
        }
        Coverage::Blend => blend_constant_span(simd, middle, pixel, cov),
      }
    }
  }
}

fn paint_sampled_pixel(
  row: &mut [[u8; 4]],
  px: u32,
  spans: [Option<HorizontalSpan>; 4],
  pixel: [u8; 4],
  mode: &Coverage,
) -> Result<(), Never> {
  let left = f64::from(px);
  let right = left + 1.0;
  let mut sum = 0.0_f64;

  for span in spans {
    match span {
      Some(HorizontalSpan {
        edges: [span_left, span_right],
      }) => {
        sum += (span_right.min(right) - span_left.max(left)).max(0.0);
      }
      None => {}
    }
  }

  let Ok(cov) = whole_u8((sum * 0.25).clamp(0.0, 1.0) * 255.0);
  let Ok(at) = index(px);

  match row.get_mut(at) {
    Some(target) => write_pixel(target, pixel, cov, mode),
    None => Ok(()),
  }
}

fn write_pixel(
  target: &mut [u8; 4],
  pixel: [u8; 4],
  coverage: u8,
  mode: &Coverage,
) -> Result<(), Never> {
  match mode {
    Coverage::Clear => {
      let Ok(tinted) = premultiply_coverage(pixel, coverage);
      *target = tinted;
      Ok(())
    }
    Coverage::Blend => blend_over(target, pixel, coverage),
  }
}

fn div_255(value: u16) -> Result<u8, Never> {
  let rounded = value.within_limits_add(128);
  let shifted = rounded
    .within_limits_add(rounded.wrapping_shr(8))
    .wrapping_shr(8);

  fitted::<u16, u8>(shifted)
}

fn premultiply_coverage(pixel: [u8; 4], coverage: u8) -> Result<[u8; 4], Never> {
  match coverage {
    0 => Ok([0, 0, 0, 0]),
    255 => Ok(pixel),
    alpha => {
      let a = u16::from(alpha);
      let [c0, c1, c2, _] = pixel;
      let Ok(b0) = div_255(u16::from(c0).within_limits_multiply(a));
      let Ok(b1) = div_255(u16::from(c1).within_limits_multiply(a));
      let Ok(b2) = div_255(u16::from(c2).within_limits_multiply(a));

      Ok([b0, b1, b2, alpha])
    }
  }
}

fn blend_over(target: &mut [u8; 4], pixel: [u8; 4], coverage: u8) -> Result<(), Never> {
  match coverage {
    0 => Ok(()),
    255 => {
      *target = pixel;
      Ok(())
    }
    alpha => {
      let a = u16::from(alpha);
      let uncovered = 255_u16.within_limits_subtract(a);

      for (dst, src) in target.iter_mut().zip(pixel) {
        let Ok(channel) = div_255(
          u16::from(src)
            .within_limits_multiply(a)
            .within_limits_add(u16::from(*dst).within_limits_multiply(uncovered)),
        );
        *dst = channel;
      }

      Ok(())
    }
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
  use console_core_color::{Oklch, Rgba};
  use console_core_geometry::{Point, Size};
  use console_core_iteration::reject::*;
  use console_core_path_rasterizer::{LineCap, Paint, PathBuilder, Stroke, Transform};
  use console_core_shapes::{Clip, Edge, Font, Line, Panel, Round, Shape, Text, Weight};

  use super::{div_255, paint_ground, paint_line};
  use crate::raster::Canvas;
  use crate::{Frame, onto_region};

  #[derive(Debug)]
  struct CheckError(String);

  impl std::fmt::Display for CheckError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      to.write_str(&self.0)
    }
  }

  impl From<crate::Cannot> for CheckError {
    fn from(fault: crate::Cannot) -> Self {
      Self(fault.to_string())
    }
  }

  fn sample_color(hex: &str) -> Result<Oklch, CheckError> {
    let rgba = Rgba::of(hex).map_err(|fault| CheckError(fault.to_string()))?;
    let Ok(oklch) = Oklch::of(rgba);

    Ok(oklch)
  }

  fn mismatched_pixels(
    pair: [&[u8]; 2],
    tolerance: u8,
  ) -> Result<u32, console_core_never::Never> {
    let [left, right] = pair;
    let total = left
      .as_chunks::<4>()
      .0
      .iter()
      .zip(right.as_chunks::<4>().0.iter())
      .reject(|(a, b)| {
        !a.iter()
          .zip(b.iter())
          .any(|(ca, cb)| ca.abs_diff(*cb) > tolerance)
      })
      .fold(0u32, |acc, _| acc.within_limits_add(1));

    Ok(total)
  }

  fn transform_for(
    frame: Frame,
    origin: Point<i32>,
  ) -> Result<Transform, console_core_never::Never> {
    let Ok(ratio) = crate::ratio(frame);
    let Ok(sx) = console_core_number_conversion::narrow_f32(ratio.width);
    let Ok(sy) = console_core_number_conversion::narrow_f32(ratio.height);
    let Ok(scale) =
      Transform::from_scale_factors(console_core_paths::ScaleFactors { x: sx, y: sy });
    let Ok(left) = console_core_number_conversion::narrow_f32(-f64::from(origin.x));
    let Ok(top) = console_core_number_conversion::narrow_f32(-f64::from(origin.y));

    scale.pre_translate_by(console_core_paths::Point { x: left, y: top })
  }

  fn buffer_of(frame: Frame, ground: [u8; 4]) -> Result<Vec<u8>, console_core_never::Never> {
    let pixel_count =
      u64::from(frame.device.width).within_limits_multiply(u64::from(frame.device.height));
    let Ok(count) = console_core_number_conversion::index(pixel_count);

    Ok(std::iter::repeat_n(ground, count).flatten().collect())
  }

  fn render_reference_panel(
    frame: Frame,
    origin: Point<i32>,
    panel: &Panel,
    clip: Option<Clip>,
    ground: [u8; 4],
  ) -> Result<Vec<u8>, CheckError> {
    let Ok(mut pixels) = buffer_of(frame, ground);
    let Ok(transform) = transform_for(frame, origin);
    let mut canvas = Canvas::new(&mut pixels, frame.device, transform)?;

    match clip {
      Some(active) => canvas.set_clip(active)?,
      None => {}
    }

    let Ok(fill) = crate::color(panel.fill);
    let Ok(()) = crate::panel_path(&mut canvas, panel, fill, None);

    match panel.edge {
      Edge::None => {}
      Edge::Of { wide, color } => {
        let Ok(ink) = crate::color(color);
        let Ok(width) = console_core_number_conversion::narrow_f32(f64::from(wide));
        let Ok(()) = crate::panel_path(&mut canvas, panel, ink, Some(width));
      }
    }

    drop(canvas);
    Ok(pixels)
  }

  fn render_fast_panel(
    frame: Frame,
    origin: Point<i32>,
    panel: &Panel,
    clip: Option<Clip>,
    ground: [u8; 4],
  ) -> Result<Vec<u8>, CheckError> {
    let Ok(mut pixels) = buffer_of(frame, ground);
    let Ok(transform) = transform_for(frame, origin);
    let mut canvas = Canvas::new(&mut pixels, frame.device, transform)?;

    match clip {
      Some(active) => canvas.set_clip(active)?,
      None => {}
    }

    crate::draw_panel(&mut canvas, panel)?;
    drop(canvas);
    Ok(pixels)
  }

  #[test]
  fn div_255_is_bit_exact_for_all_u8_products() {
    for a in 0u16..=255 {
      for b in 0u16..=255 {
        let product = a.within_limits_multiply(b);
        let expected = product.within_limits_add(127).within_limits_divide(255);
        let Ok(actual) = div_255(product);
        assert_eq!(u16::from(actual), expected);
      }
    }
  }

  fn test_panel_clips() -> Result<[Option<Clip>; 4], console_core_never::Never> {
    Ok([
      None,
      Some(Clip::To {
        at: Point { x: 10, y: 8 },
        size: Size {
          width: 80,
          height: 60,
        },
      }),
      Some(Clip::To {
        at: Point { x: 24, y: 20 },
        size: Size {
          width: 30,
          height: 20,
        },
      }),
      Some(Clip::To {
        at: Point { x: 75, y: 55 },
        size: Size {
          width: 10,
          height: 10,
        },
      }),
    ])
  }

  fn check_panel_scale(
    scale: [u32; 2],
    fill: Oklch,
    edge_color: Oklch,
  ) -> Result<(), CheckError> {
    let [num, den] = scale;
    let ground = [24, 32, 40, 255];
    let points = Size {
      width: 80,
      height: 60,
    };
    let Ok(device) = points.map(|side: u32| side.within_limits_multiply(num).div_ceil(den));
    let frame = Frame { device, points };
    let origin = Point { x: 10, y: 8 };
    let Ok(clips) = test_panel_clips();

    for (round, edge) in [
      (Round(0), Edge::None),
      (
        Round(0),
        Edge::Of {
          wide: 2,
          color: edge_color,
        },
      ),
      (Round(8), Edge::None),
      (
        Round(12),
        Edge::Of {
          wide: 2,
          color: edge_color,
        },
      ),
      (Round(40), Edge::None),
    ] {
      let panel = Panel {
        at: Point { x: 16, y: 14 },
        size: Size {
          width: 52,
          height: 36,
        },
        round,
        fill,
        edge,
      };

      for clip in clips {
        let expected = render_reference_panel(frame, origin, &panel, clip, ground)?;
        let actual = render_fast_panel(frame, origin, &panel, clip, ground)?;
        let Ok(far_off) = mismatched_pixels([&actual, &expected], 60);
        assert_eq!(
          far_off, 0,
          "scale {num}/{den} round {round:?} clip {clip:?}"
        );
      }
    }

    Ok(())
  }

  #[test]
  fn fast_panels_match_reference_across_scales_radii_edges_and_clips() -> Result<(), CheckError> {
    let fill = sample_color("3366cc")?;
    let edge_color = sample_color("ffaa22")?;

    for scale in [[1u32, 1u32], [5, 4], [3, 2], [2, 1], [5, 2]] {
      check_panel_scale(scale, fill, edge_color)?;
    }

    Ok(())
  }

  #[test]
  fn paint_ground_matches_clear_plus_reference_for_rounded_full_frame() -> Result<(), CheckError>
  {
    let fill = sample_color("1c2230")?;
    let edge_color = sample_color("88aaff")?;
    let points = Size {
      width: 96,
      height: 64,
    };
    let origin = Point { x: 12, y: 20 };

    for (num, den) in [(1u32, 1u32), (3, 2), (5, 2)] {
      let Ok(device) = points.map(|side: u32| side.within_limits_multiply(num).div_ceil(den));
      let frame = Frame { device, points };
      let panel = Panel {
        at: origin,
        size: points,
        round: Round(12),
        fill,
        edge: Edge::Of {
          wide: 2,
          color: edge_color,
        },
      };
      let expected = render_reference_panel(frame, origin, &panel, None, [0, 0, 0, 0])?;
      let Ok(mut actual) = buffer_of(frame, [99, 99, 99, 99]);
      let Ok(transform) = transform_for(frame, origin);
      let mut canvas = Canvas::new(&mut actual, device, transform)?;
      let Ok(fill_color) = crate::color(panel.fill);
      let Ok(_painted) = paint_ground(&mut canvas, frame, &panel, origin, fill_color, &[]);
      drop(canvas);

      let Ok(far_off) = mismatched_pixels([&actual, &expected], 60);
      assert_eq!(far_off, 0, "ground scale {num}/{den}");
    }

    Ok(())
  }

  fn check_opaque_cover_scale(scale: [u32; 2], colors: [Oklch; 4]) -> Result<(), CheckError> {
    let [num, den] = scale;
    let [ground, row_a, row_b, edge_c] = colors;
    let points = Size {
      width: 140,
      height: 100,
    };
    let origin = Point { x: 10, y: 12 };
    let Ok(device) = points.map(|side: u32| side.within_limits_multiply(num).div_ceil(den));
    let frame = Frame { device, points };
    let bg = Panel {
      at: origin,
      size: points,
      round: Round(12),
      fill: ground,
      edge: Edge::Of {
        wide: 2,
        color: edge_c,
      },
    };
    let shapes = [
      Shape::Panel(bg),
      Shape::Panel(Panel {
        at: Point { x: 16, y: 20 },
        size: Size {
          width: 128,
          height: 28,
        },
        round: Round(8),
        fill: row_a,
        edge: Edge::None,
      }),
      Shape::Clip(Clip::To {
        at: Point { x: 20, y: 40 },
        size: Size {
          width: 90,
          height: 50,
        },
      }),
      Shape::Panel(Panel {
        at: Point { x: 14, y: 52 },
        size: Size {
          width: 120,
          height: 30,
        },
        round: Round(10),
        fill: row_b,
        edge: Edge::Of {
          wide: 2,
          color: edge_c,
        },
      }),
      Shape::Clip(Clip::Lifted),
    ];
    let Ok(mut actual) = buffer_of(frame, [0xfe, 0xca, 0xbe, 0xef]);
    let Ok(mut expected) = buffer_of(frame, [0x11, 0x22, 0x33, 0x44]);

    onto_region(&mut actual, frame, &shapes, origin)?;

    let Ok(transform) = transform_for(frame, origin);
    let mut canvas = Canvas::new(&mut expected, device, transform)?;
    let Ok(fill_color) = crate::color(bg.fill);
    let Ok(_painted) = paint_ground(&mut canvas, frame, &bg, origin, fill_color, &[]);

    match shapes.get(1..) {
      Some(rest) => {
        for shape in rest {
          check_shape(&mut canvas, shape)?;
        }
      }
      None => {}
    }

    drop(canvas);
    assert_eq!(actual, expected, "bit-exact opaque cover at {num}/{den}");

    Ok(())
  }

  fn check_shape(canvas: &mut Canvas<'_>, shape: &Shape) -> Result<(), CheckError> {
    match shape {
      Shape::Panel(panel) => crate::draw_panel(canvas, panel)?,
      Shape::Clip(clip) => canvas.set_clip(*clip)?,
      Shape::Line(_) | Shape::Text(_) | Shape::Picture(_) | Shape::Cropped(_) => {}
    }

    Ok(())
  }

  #[test]
  fn covered_ground_is_bit_exact_with_full_paint_on_poisoned_buffers() -> Result<(), CheckError> {
    let colors = prepare_colors()?;

    for scale in [[1u32, 1u32], [5, 4], [3, 2], [2, 1], [5, 2]] {
      check_opaque_cover_scale(scale, colors)?;
    }

    Ok(())
  }

  #[cfg(test)]
  fn prepare_colors() -> Result<[Oklch; 4], CheckError> {
    let c0 = sample_color("1a1d24")?;
    let c1 = sample_color("2a3240")?;
    let c2 = sample_color("3a4a60")?;
    let c3 = sample_color("88aaff")?;
    let colors = [c0, c1, c2, c3];
    Ok(colors)
  }

  #[test]
  fn fast_lines_match_reference_stroke_path() -> Result<(), CheckError> {
    let ink = sample_color("ee4488")?;
    let points = Size {
      width: 80,
      height: 40,
    };
    let origin = Point { x: 4, y: 6 };

    for (num, den) in [(1u32, 1u32), (3, 2), (5, 2)] {
      let Ok(device) = points.map(|side: u32| side.within_limits_multiply(num).div_ceil(den));
      let frame = Frame { device, points };
      let Ok(transform) = transform_for(frame, origin);

      for line in [
        Line {
          from: Point { x: 10, y: 20 },
          to: Point { x: 70, y: 20 },
          width: 4,
          color: ink,
        },
        Line {
          from: Point { x: 30, y: 10 },
          to: Point { x: 30, y: 36 },
          width: 2,
          color: ink,
        },
      ] {
        let Ok(mut expected) = buffer_of(frame, [20, 20, 20, 255]);
        let Ok(mut actual) = buffer_of(frame, [20, 20, 20, 255]);
        let Ok(ink_color) = crate::color(line.color);

        {
          let mut canvas = Canvas::new(&mut expected, device, transform)?;
          let Ok(mut builder) = PathBuilder::new();
          let Ok(fx) = console_core_number_conversion::narrow_f32(f64::from(line.from.x));
          let Ok(fy) = console_core_number_conversion::narrow_f32(f64::from(line.from.y));
          let Ok(tx) = console_core_number_conversion::narrow_f32(f64::from(line.to.x));
          let Ok(ty) = console_core_number_conversion::narrow_f32(f64::from(line.to.y));
          let Ok(()) = builder.move_to_pt(console_core_paths::Point { x: fx, y: fy });
          let Ok(()) = builder.line_to_pt(console_core_paths::Point { x: tx, y: ty });
          let Ok(finished) = builder.finish();

          match finished {
            Some(path) => {
              let mut paint_cfg = Paint::default();
              let Ok(buf_color) = crate::raster::buffer_color(ink_color);
              let Ok(()) = paint_cfg.set_color(buf_color);
              let Ok(w) = console_core_number_conversion::narrow_f32(f64::from(line.width));
              let Ok(()) = canvas.pixels.stroke_path(
                &path,
                &paint_cfg,
                &Stroke {
                  width: w,
                  line_cap: LineCap::Round,
                  ..Stroke::default()
                },
                canvas.transform,
                None,
              );
            }
            None => {}
          }
        }

        {
          let mut canvas = Canvas::new(&mut actual, device, transform)?;
          let Ok(_painted) = paint_line(&mut canvas, &line, ink_color);
        }

        let Ok(far_off) = mismatched_pixels([&actual, &expected], 28);
        assert_eq!(far_off, 0, "line scale {num}/{den} width {}", line.width);
      }
    }

    Ok(())
  }

  fn check_glyph_rows(
    [unclipped, clipped]: [&[u8]; 2],
    device: Size<u32>,
    clip_x: u32,
    bg: Oklch,
  ) -> Result<(), console_core_never::Never> {
    let Ok(bg_color) = crate::color(bg);
    let Ok(bg_u8) = bg_color.to_color_u8();
    let Ok(bg_pixel) = crate::raster::buffer_pixel(bg_u8);
    let Ok(stride) = console_core_number_conversion::index(device.width);
    let Ok(split) = console_core_number_conversion::index(clip_x);

    for (left_row, right_row) in unclipped
      .as_chunks::<4>()
      .0
      .chunks_exact(stride.max(1))
      .zip(clipped.as_chunks::<4>().0.chunks_exact(stride.max(1)))
    {
      match (left_row.get(..split), right_row.get(..split)) {
        (Some(a), Some(b)) => assert_eq!(a, b),
        _ => {}
      }

      match right_row.get(split..) {
        Some(after) => assert!(after.iter().all(|pixel| *pixel == bg_pixel)),
        None => {}
      }
    }

    Ok(())
  }

  #[test]
  fn device_glyph_blitting_matches_exact_text_clipping() -> Result<(), CheckError> {
    let ink = sample_color("f0f4ff")?;
    let bg = sample_color("101820")?;
    let points = Size {
      width: 120,
      height: 40,
    };
    let origin = Point { x: 0, y: 0 };
    let font = Font {
      family: "Noto Sans".to_owned(),
      height: 16,
    };

    for (num, den) in [(1u32, 1u32), (5, 2)] {
      let Ok(device) = points.map(|side: u32| side.within_limits_multiply(num).div_ceil(den));
      let frame = Frame { device, points };
      let Ok(mut unclipped) = buffer_of(frame, [0, 0, 0, 0]);
      let Ok(mut clipped) = buffer_of(frame, [0, 0, 0, 0]);
      let panel = Shape::Panel(Panel {
        at: origin,
        size: points,
        round: Round(0),
        fill: bg,
        edge: Edge::None,
      });
      let words = Shape::Text(Text {
        at: Point { x: 8, y: 8 },
        width: 100,
        said: "Document 123".to_owned(),
        weight: Weight::Plain,
        font: font.clone(),
        ink,
      });

      onto_region(
        &mut unclipped,
        frame,
        &[panel.clone(), words.clone()],
        origin,
      )?;
      onto_region(
        &mut clipped,
        frame,
        &[
          panel,
          Shape::Clip(Clip::To {
            at: Point { x: 0, y: 0 },
            size: Size {
              width: 50,
              height: 40,
            },
          }),
          words,
          Shape::Clip(Clip::Lifted),
        ],
        origin,
      )?;

      let clip_x = 50u32.within_limits_multiply(num).div_ceil(den);
      let Ok(()) = check_glyph_rows([&unclipped, &clipped], device, clip_x, bg);
    }

    Ok(())
  }
}
