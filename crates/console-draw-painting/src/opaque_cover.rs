//! Y-X banded opaque cover subtraction for full-frame ground fills.
//!
//! When a full-frame opaque ground panel is followed by opaque foreground
//! panels, every device pixel inside a foreground panel's guaranteed-opaque
//! interior is overwritten unconditionally later in the same pass. Subtracting
//! those opaque rectangles by horizontal band lets the ground fill skip the
//! covered spans without changing a single output pixel.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use std::cmp::Ordering;

use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_u32};
use console_core_path_rasterizer::Transform;
use console_core_paths::HasSkewAnswer;
use console_core_shapes::{Clip, Panel, Round, Shape};

use crate::raster::ClipBounds;

const MAX_BOXES: u32 = 64;
const MAX_Y_EVENTS: u32 = 130;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
  pub(crate) start: u32,
  pub(crate) end: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct VisibleSpans<const CAP: usize = 65> {
  spans: [Span; CAP],
  count: u32,
}

impl<const CAP: usize> VisibleSpans<CAP> {
  pub(crate) fn as_slice(&self) -> Result<&[Span], Never> {
    let Ok(cap) = fitted::<_, u32>(CAP);
    let Ok(len) = index(self.count.min(cap));

    Ok(match self.spans.get(..len) {
      Some(slice) => slice,
      None => &[],
    })
  }
}

pub(crate) struct OpaqueCover {
  rects: [ClipBounds; 64],
  count: u32,
}

impl OpaqueCover {
  pub(crate) fn empty() -> Result<Self, Never> {
    let zero = ClipBounds {
      left: 0,
      top: 0,
      right: 0,
      bottom: 0,
    };

    Ok(Self {
      rects: [zero; 64],
      count: 0,
    })
  }

  pub(crate) fn as_slice(&self) -> Result<&[ClipBounds], Never> {
    let Ok(len) = index(self.count.min(MAX_BOXES));

    Ok(match self.rects.get(..len) {
      Some(slice) => slice,
      None => &[],
    })
  }

  fn push(&mut self, rect: ClipBounds) -> Result<(), Never> {
    match (
      rect.left < rect.right,
      rect.top < rect.bottom,
      self.count < MAX_BOXES,
    ) {
      (true, true, true) => {
        let Ok(slot) = index(self.count);

        match self.rects.get_mut(slot) {
          Some(cell) => {
            *cell = rect;
            self.count = self.count.within_limits_add(1);
          }
          None => {}
        }
      }
      _ => {}
    }

    Ok(())
  }

  pub(crate) fn collect(
    viewport: Size<u32>,
    transform: Transform,
    shapes: &[Shape],
  ) -> Result<Self, Never> {
    let Ok(mut collected) = Self::empty();
    let Ok(skew) = transform.has_skew();

    match skew {
      HasSkewAnswer::No => {}
      HasSkewAnswer::Yes => return Ok(collected),
    }

    let full = ClipBounds {
      left: 0,
      top: 0,
      right: viewport.width,
      bottom: viewport.height,
    };
    let mut active_clip = Some(full);

    for shape in shapes {
      match shape {
        Shape::Clip(Clip::Lifted) => active_clip = Some(full),
        Shape::Clip(Clip::To { at, size }) => {
          let Ok(clipped) = opaque_clip_bounds(viewport, transform, *at, *size);
          active_clip = clipped;
        }
        Shape::Panel(panel) => {
          let Ok(()) = push_panel_cover(&mut collected, transform, active_clip, panel);
        }
        Shape::Text(_) | Shape::Line(_) | Shape::Picture(_) | Shape::Cropped(_) => {}
      }
    }

    Ok(collected)
  }
}

fn intersect_bounds(a: ClipBounds, b: ClipBounds) -> Result<ClipBounds, Never> {
  Ok(ClipBounds {
    left: a.left.max(b.left),
    top: a.top.max(b.top),
    right: a.right.min(b.right),
    bottom: a.bottom.min(b.bottom),
  })
}

fn opaque_clip_bounds(
  viewport: Size<u32>,
  transform: Transform,
  at: Point<i32>,
  size: Size<u32>,
) -> Result<Option<ClipBounds>, Never> {
  let sx = f64::from(transform.sx);
  let sy = f64::from(transform.sy);
  let tx = f64::from(transform.tx);
  let ty = f64::from(transform.ty);
  let x0 = f64::from(at.x) * sx + tx;
  let y0 = f64::from(at.y) * sy + ty;
  let x1 = (f64::from(at.x) + f64::from(size.width)) * sx + tx;
  let y1 = (f64::from(at.y) + f64::from(size.height)) * sy + ty;
  let Ok(bounds) = inner_device_rect([x0, y0, x1, y1], viewport);

  Ok(
    match (bounds.left < bounds.right, bounds.top < bounds.bottom) {
      (true, true) => Some(bounds),
      _ => None,
    },
  )
}

fn inner_device_rect(edges: [f64; 4], limit: Size<u32>) -> Result<ClipBounds, Never> {
  let [x0, y0, x1, y1] = edges;
  let Ok(left) = toward_zero_u32(x0.ceil().clamp(0.0, f64::from(limit.width)));
  let Ok(top) = toward_zero_u32(y0.ceil().clamp(0.0, f64::from(limit.height)));
  let Ok(right) = toward_zero_u32(x1.floor().clamp(0.0, f64::from(limit.width)));
  let Ok(bottom) = toward_zero_u32(y1.floor().clamp(0.0, f64::from(limit.height)));

  Ok(ClipBounds {
    left: left.min(limit.width),
    top: top.min(limit.height),
    right: right.min(limit.width),
    bottom: bottom.min(limit.height),
  })
}

fn push_panel_cover(
  collected: &mut OpaqueCover,
  transform: Transform,
  active_clip: Option<ClipBounds>,
  panel: &Panel,
) -> Result<(), Never> {
  let clip = match (active_clip, panel.size.width, panel.size.height) {
    (Some(clip), 1.., 1..) => clip,
    _ => return Ok(()),
  };
  let sx = f64::from(transform.sx);
  let sy = f64::from(transform.sy);
  let tx = f64::from(transform.tx);
  let ty = f64::from(transform.ty);
  let width = f64::from(panel.size.width);
  let height = f64::from(panel.size.height);
  let Round(round) = panel.round;
  let clamped_r = f64::from(round).min(width * 0.5).min(height * 0.5);
  let x0 = f64::from(panel.at.x) * sx + tx;
  let y0 = f64::from(panel.at.y) * sy + ty;
  let x1 = (f64::from(panel.at.x) + width) * sx + tx;
  let y1 = (f64::from(panel.at.y) + height) * sy + ty;
  let rx = clamped_r * sx;
  let ry = clamped_r * sy;
  let limit = Size {
    width: clip.right,
    height: clip.bottom,
  };
  let Ok(horizontal_box) = inner_device_rect([x0, y0 + ry, x1, y1 - ry], limit);
  let Ok(clipped_h) = intersect_bounds(horizontal_box, clip);
  let Ok(()) = collected.push(clipped_h);

  match round {
    0 => Ok(()),
    1.. => {
      let Ok(vertical_box) = inner_device_rect([x0 + rx, y0, x1 - rx, y1], limit);
      let Ok(clipped_v) = intersect_bounds(vertical_box, clip);
      collected.push(clipped_v)
    }
  }
}

pub(crate) fn visible_spans(range: Span, covered: &[Span]) -> Result<VisibleSpans<65>, Never> {
  visible_spans_bounded::<64, 65>(range, covered)
}

pub(crate) fn visible_spans_bounded<const IN_CAP: usize, const OUT_CAP: usize>(
  range: Span,
  covered: &[Span],
) -> Result<VisibleSpans<OUT_CAP>, Never> {
  let empty = Span { start: 0, end: 0 };
  let mut result = VisibleSpans {
    spans: [empty; OUT_CAP],
    count: 0,
  };

  match range.start.cmp(&range.end) {
    Ordering::Less => {}
    Ordering::Equal | Ordering::Greater => return Ok(result),
  }

  let Ok(in_cap) = fitted::<_, u32>(IN_CAP);
  let mut clipped = [empty; IN_CAP];
  let Ok(clipped_count) =
    visible_spans_bounded_clipped_count(range, covered, in_cap, &mut clipped);

  let Ok(clipped_len) = index(clipped_count);

  match clipped.get_mut(..clipped_len) {
    Some(active) => {
      let Ok(()) = sort_spans(active);
      let Ok(()) = sweep_visible(range, active, &mut result);
    }
    None => {}
  }

  Ok(result)
}

fn visible_spans_bounded_clipped_count<const IN_CAP: usize>(
  range: Span,
  covered: &[Span],
  in_cap: u32,
  clipped: &mut [Span; IN_CAP],
) -> Result<u32, Never> {
  let mut clipped_count: u32 = 0;

  for span in covered {
    let start = span.start.max(range.start);
    let end = span.end.min(range.end);

    match (start < end, clipped_count < in_cap) {
      (true, true) => {
        let Ok(slot) = index(clipped_count);

        match clipped.get_mut(slot) {
          Some(cell) => {
            *cell = Span { start, end };
            clipped_count = clipped_count.within_limits_add(1);
          }
          None => {}
        }
      }
      _ => {}
    }
  }

  Ok(clipped_count)
}

fn sweep_visible<const OUT_CAP: usize>(
  range: Span,
  sorted_covered: &[Span],
  result: &mut VisibleSpans<OUT_CAP>,
) -> Result<(), Never> {
  let mut cursor = range.start;

  for interval in sorted_covered {
    match cursor.cmp(&interval.start) {
      Ordering::Less => {
        let Ok(()) = push_span(
          result,
          Span {
            start: cursor,
            end: interval.start,
          },
        );
      }
      Ordering::Equal | Ordering::Greater => {}
    }

    cursor = cursor.max(interval.end);
  }

  match cursor.cmp(&range.end) {
    Ordering::Less => push_span(
      result,
      Span {
        start: cursor,
        end: range.end,
      },
    ),
    Ordering::Equal | Ordering::Greater => Ok(()),
  }
}

fn sort_spans(spans: &mut [Span]) -> Result<(), Never> {
  let Ok(len) = fitted::<_, u32>(spans.len());

  for step in 1..len {
    let Ok(()) = insert_span_sorted(spans, step);
  }

  Ok(())
}

fn insert_span_sorted(spans: &mut [Span], step: u32) -> Result<(), Never> {
  let Ok(key_slot) = index(step);
  let key = match spans.get(key_slot) {
    Some(value) => *value,
    None => return Ok(()),
  };
  let mut pos = step;

  for _ in 0..step {
    let prev = pos.within_limits_subtract(1);
    let Ok(prev_slot) = index(prev);
    let prev_span = match spans.get(prev_slot) {
      Some(value) => *value,
      None => break,
    };

    match prev_span.start.cmp(&key.start) {
      Ordering::Greater => {
        let Ok(pos_slot) = index(pos);

        match spans.get_mut(pos_slot) {
          Some(cell) => *cell = prev_span,
          None => break,
        }

        pos = prev;
      }
      Ordering::Less | Ordering::Equal => break,
    }
  }

  insert_span_sorted_with_pos(spans, key, pos)
}

fn insert_span_sorted_with_pos(spans: &mut [Span], key: Span, pos: u32) -> Result<(), Never> {
  let Ok(final_slot) = index(pos);

  match spans.get_mut(final_slot) {
    Some(cell) => *cell = key,
    None => {}
  }

  Ok(())
}

fn push_span<const OUT_CAP: usize>(
  list: &mut VisibleSpans<OUT_CAP>,
  span: Span,
) -> Result<(), Never> {
  let Ok(cap) = fitted::<_, u32>(OUT_CAP);

  match (span.start < span.end, list.count < cap) {
    (true, true) => {
      let Ok(slot) = index(list.count);

      match list.spans.get_mut(slot) {
        Some(cell) => {
          *cell = span;
          list.count = list.count.within_limits_add(1);
        }
        None => {}
      }
    }
    _ => {}
  }

  Ok(())
}

pub(crate) struct YBreakpoints {
  ys: [u32; 130],
  count: u32,
}

impl YBreakpoints {
  pub(crate) fn as_slice(&self) -> Result<&[u32], Never> {
    let Ok(len) = index(self.count.min(MAX_Y_EVENTS));

    Ok(match self.ys.get(..len) {
      Some(slice) => slice,
      None => &[],
    })
  }
}

pub(crate) fn y_breakpoints(band: Span, covered: &[ClipBounds]) -> Result<YBreakpoints, Never> {
  let mut result = YBreakpoints {
    ys: [0; 130],
    count: 0,
  };

  match band.start.cmp(&band.end) {
    Ordering::Less => {}
    Ordering::Equal | Ordering::Greater => return Ok(result),
  }

  let Ok(()) = push_y(&mut result, band.start);
  let Ok(()) = push_y(&mut result, band.end);

  for rect in covered {
    let Ok(()) = y_breakpoints_for_rect(band, &mut result, rect);
  }

  let Ok(len) = index(result.count);

  match result.ys.get_mut(..len) {
    Some(active) => {
      active.sort_unstable();
      let Ok(unique) = dedup_u32(active);
      result.count = unique;
    }
    None => {}
  }

  Ok(result)
}

fn y_breakpoints_for_rect(
  band: Span,
  result: &mut YBreakpoints,
  rect: &ClipBounds,
) -> Result<(), Never> {
  let top = rect.top.max(band.start).min(band.end);
  let bottom = rect.bottom.max(band.start).min(band.end);

  match top.cmp(&bottom) {
    Ordering::Less => {
      let Ok(()) = push_y(result, top);
      let Ok(()) = push_y(result, bottom);
    }
    Ordering::Equal | Ordering::Greater => {}
  }

  Ok(())
}

fn push_y(list: &mut YBreakpoints, y: u32) -> Result<(), Never> {
  match list.count.cmp(&MAX_Y_EVENTS) {
    Ordering::Less => {
      let Ok(slot) = index(list.count);

      match list.ys.get_mut(slot) {
        Some(cell) => {
          *cell = y;
          list.count = list.count.within_limits_add(1);
        }
        None => {}
      }
    }
    Ordering::Equal | Ordering::Greater => {}
  }

  Ok(())
}

struct DedupSample {
  write: u32,
  current: u32,
  previous: u32,
}

fn keep_distinct(sorted: &mut [u32], sample: DedupSample) -> Result<u32, Never> {
  match sample.current.cmp(&sample.previous) {
    Ordering::Equal => Ok(sample.write),
    Ordering::Less | Ordering::Greater => {
      let Ok(write_slot) = index(sample.write);

      match sorted.get_mut(write_slot) {
        Some(cell) => {
          *cell = sample.current;
          Ok(sample.write.within_limits_add(1))
        }
        None => Ok(sample.write),
      }
    }
  }
}

fn dedup_u32(sorted: &mut [u32]) -> Result<u32, Never> {
  let Ok(len) = fitted::<_, u32>(sorted.len());

  match len {
    0 => return Ok(0),
    1.. => {}
  }

  let mut write: u32 = 1;

  for read in 1..len {
    let Ok(read_slot) = index(read);
    let Ok(prev_slot) = index(write.within_limits_subtract(1));
    let pair = (
      sorted.get(read_slot).copied(),
      sorted.get(prev_slot).copied(),
    );

    match pair {
      (Some(current), Some(previous)) => {
        let Ok(next) = keep_distinct(
          sorted,
          DedupSample {
            write,
            current,
            previous,
          },
        );
        write = next;
      }
      _ => {}
    }
  }

  Ok(write)
}

pub(crate) fn active_x_spans(
  band: Span,
  covered: &[ClipBounds],
) -> Result<([Span; 64], u32), Never> {
  let empty = Span { start: 0, end: 0 };
  let mut active = [empty; 64];
  let mut count: u32 = 0;

  for rect in covered {
    match (
      rect.top <= band.start,
      rect.bottom >= band.end,
      rect.left < rect.right,
      count < MAX_BOXES,
    ) {
      (true, true, true, true) => {
        let Ok(slot) = index(count);

        match active.get_mut(slot) {
          Some(cell) => {
            *cell = Span {
              start: rect.left,
              end: rect.right,
            };
            count = count.within_limits_add(1);
          }
          None => {}
        }
      }
      _ => {}
    }
  }

  Ok((active, count))
}

#[cfg(kani)]
#[path = "../proofs/opaque_cover.rs"]
mod proofs;
