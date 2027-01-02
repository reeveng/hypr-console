//! Find the part of an output affected by changes to its paint order or pictures.

use super::{Border, PictureRevision, SceneRevision};
use console_compositor_core::output::{AxisProjection, OutputGeometry};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, PixelRegions, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_picture_scaling::SamplingAxis;
use core::ops::Range;

pub(crate) enum SceneDamage {
  Full,
  Partial {
    pictures: Option<PixelRegions>,
    cursor: Equality,
  },
}

impl SceneRevision {
  pub(crate) fn changes(&self, before: &Self, pixels: Size<u32>) -> Result<SceneDamage, Never> {
    let Ok(output) = self.same_output(before);

    match output {
      Equality::Unequal => return Ok(SceneDamage::Full),
      Equality::Equal => {}
    }

    let geometry = OutputGeometry {
      pixels,
      logical: self.geometry.logical,
    };
    let Ok((old, new)) = changed_pictures(&before.pictures, &self.pictures);
    let Ok(pictures) = match Equality::from(old.len() == new.len()) {
      Equality::Equal => paired_damage(old, new, self.origin, geometry),
      Equality::Unequal => full_slice_damage(old, new, self.origin, geometry),
    };

    Ok(SceneDamage::Partial {
      pictures,
      cursor: Equality::from(self.cursor == before.cursor),
    })
  }
}

fn full_slice_damage(
  old: &[PictureRevision],
  new: &[PictureRevision],
  origin: Point<i32>,
  geometry: OutputGeometry,
) -> Result<Option<PixelRegions>, Never> {
  SceneDamage::repairs(old.iter().chain(new).flat_map(|picture| {
    let Ok(area) = picture.bounds_on(origin, geometry);
    area
  }))
}

fn paired_damage(
  old: &[PictureRevision],
  new: &[PictureRevision],
  origin: Point<i32>,
  geometry: OutputGeometry,
) -> Result<Option<PixelRegions>, Never> {
  let mut accumulated: Option<PixelRegions> = None;

  for (previous, current) in old.iter().zip(new.iter()) {
    match Equality::from(previous == current) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let Ok(change) = current.changes_from(previous, origin, geometry);

    let Ok(combined) = SceneDamage::combine(accumulated, change);
    accumulated = combined;
  }

  Ok(accumulated)
}

impl SceneDamage {
  pub(crate) fn combine(
    previous: Option<PixelRegions>,
    change: Option<PixelRegions>,
  ) -> Result<Option<PixelRegions>, Never> {
    let (earlier, next) = match (previous, change) {
      (Some(earlier), Some(next)) => (earlier, next),
      (None, regions) | (regions, None) => return Ok(regions),
    };
    Self::union(earlier, next).map(Some)
  }

  pub(crate) fn union(
    mut earlier: PixelRegions,
    next: PixelRegions,
  ) -> Result<PixelRegions, Never> {
    let Ok(after) = next.parts();
    for &area in after {
      let Ok(combined) = Self::include(earlier, area);
      earlier = combined;
    }
    Ok(earlier)
  }

  fn include(previous: PixelRegions, area: Bounds<u32>) -> Result<PixelRegions, Never> {
    match previous {
      PixelRegions::One(_) => previous.include(area),
      PixelRegions::Pair([a, b]) => cheapest_repair(a, b, area),
    }
  }

  pub(crate) fn repairs(
    changes: impl Iterator<Item = Bounds<u32>>,
  ) -> Result<Option<PixelRegions>, Never> {
    let mut result = None;
    for area in changes {
      let Ok(size) = area.size();
      match (size.width, size.height) {
        (0, _) | (_, 0) => continue,
        (1.., 1..) => {}
      }
      let Ok(next) = match result {
        None => Ok(PixelRegions::One(area)),
        Some(previous) => Self::include(previous, area),
      };
      result = Some(next);
    }
    Ok(result)
  }
}

// Keep a distant bar update separate from nearby window or cursor changes.
// Only disjoint repairs can share a display submission without a barrier.
fn cheapest_repair(
  a: Bounds<u32>,
  b: Bounds<u32>,
  c: Bounds<u32>,
) -> Result<PixelRegions, Never> {
  let Ok(ab) = a.union(b);
  let Ok(all) = ab.union(c);
  let Ok(mut cost) = pixels(all);
  let mut best = PixelRegions::One(all);
  for (first, second, other) in [(a, b, c), (a, c, b), (b, c, a)] {
    let Ok(pair) = first.union(second);
    let Ok(common) = pair.intersect(other);
    let Ok(overlap) = pixels(common);
    if overlap != 0 {
      continue;
    }
    let Ok(joined) = pixels(pair);
    let Ok(single) = pixels(other);
    let total = joined.within_limits_add(single);
    if total < cost {
      cost = total;
      best = PixelRegions::Pair([pair, other]);
    }
  }
  Ok(best)
}

fn pixels(bounds: Bounds<u32>) -> Result<u64, Never> {
  let Ok(size) = bounds.size();
  size.area()
}

fn changed_pictures<'pictures>(
  old: &'pictures [PictureRevision],
  new: &'pictures [PictureRevision],
) -> Result<(&'pictures [PictureRevision], &'pictures [PictureRevision]), Never> {
  let mut previous = old.iter();
  let mut current = new.iter();
  let prefix = previous
    .clone()
    .zip(current.clone())
    .take_while(|(before, after)| before == after);

  for _ in prefix {
    let _ = previous.next();
    let _ = current.next();
  }

  let suffix = previous
    .clone()
    .rev()
    .zip(current.clone().rev())
    .take_while(|(before, after)| before == after);

  for _ in suffix {
    let _ = previous.next_back();
    let _ = current.next_back();
  }

  Ok((previous.as_slice(), current.as_slice()))
}

impl PictureRevision {
  fn changes_from(
    &self,
    previous: &Self,
    origin: Point<i32>,
    geometry: OutputGeometry,
  ) -> Result<Option<PixelRegions>, Never> {
    let Ok(partial) = self.incremental_damage(previous);

    match partial {
      Some(regions) => self.finish_damage(regions, origin, geometry),
      None => full_slice_damage(
        core::slice::from_ref(previous),
        core::slice::from_ref(self),
        origin,
        geometry,
      ),
    }
  }

  fn bounds_on(
    &self,
    offset: Point<i32>,
    geometry: OutputGeometry,
  ) -> Result<Option<Bounds<u32>>, Never> {
    let local = |area: Rectangle<i32>| Rectangle {
      origin: Point {
        x: area.origin.x.within_limits_subtract(offset.x),
        y: area.origin.y.within_limits_subtract(offset.y),
      },
      ..area
    };
    let Ok(area) = local(self.area).bounds();
    let Ok(bounds) = match self.border {
      Some(border) => {
        let Ok(outside) = (Border {
          area: local(border.area),
          ..border
        })
        .bounds();

        area.union(outside)
      }
      None => Ok(area),
    };
    geometry.pixel_bounds(bounds)
  }

  fn incremental_damage(&self, previous: &Self) -> Result<Option<PixelRegions>, Never> {
    let same_placement = Equality::from(
      (
        &self.surface,
        &self.area,
        &self.transform,
        &self.source,
        &self.border,
        &self.buffer_size,
        &self.revision,
      ) == (
        &previous.surface,
        &previous.area,
        &previous.transform,
        &previous.source,
        &previous.border,
        &previous.buffer_size,
        &previous.revision.wrapping_add(1),
      ),
    );
    Ok(match same_placement {
      Equality::Unequal => None,
      Equality::Equal => self.damage,
    })
  }

  fn finish_damage(
    &self,
    damage: PixelRegions,
    offset: Point<i32>,
    geometry: OutputGeometry,
  ) -> Result<Option<PixelRegions>, Never> {
    let Ok(parts) = damage.parts();
    let Ok(upright) = self.transform.picture_size(self.buffer_size);
    let local_area = Rectangle {
      origin: Point {
        x: self.area.origin.x.within_limits_subtract(offset.x),
        y: self.area.origin.y.within_limits_subtract(offset.y),
      },
      ..self.area
    };
    let Ok(placement) = local_area.bounds();
    PixelRegions::collect(parts.iter().map(|&stored| {
      let Ok(region) = self.transform.bounds_on_picture(self.buffer_size, stored);
      let Ok(x) = damage_on_axis(
        AxisProjection {
          logical: geometry.logical.width,
          pixels: geometry.pixels.width,
        },
        placement.x0..placement.x1,
        upright.width,
        self.source.map(|area| (area.origin.x, area.size.width)),
        region.x0..region.x1,
      );
      let Ok(y) = damage_on_axis(
        AxisProjection {
          logical: geometry.logical.height,
          pixels: geometry.pixels.height,
        },
        placement.y0..placement.y1,
        upright.height,
        self.source.map(|area| (area.origin.y, area.size.height)),
        region.y0..region.y1,
      );

      Bounds {
        x0: x.start,
        y0: y.start,
        x1: x.end,
        y1: y.end,
      }
    }))
  }
}

fn damage_on_axis(
  projection: AxisProjection,
  placement: Range<i32>,
  buffer_extent: u32,
  crop: Option<(f64, f64)>,
  damage: Range<u32>,
) -> Result<Range<u32>, Never> {
  let Ok(start) = projection.edge(placement.start);
  let Ok(end) = projection.edge(placement.end);
  let extent = end.within_limits_subtract(start).max(0).unsigned_abs();
  let limit = i64::from(projection.pixels);

  let first_sample = |coordinate: u32| {
    if let Some(view) = crop {
      let axis = SamplingAxis {
        offset: 0,
        length: extent,
        extent: buffer_extent,
        crop: Some(view),
      };
      let Ok(distance) = first_cropped_sample(&axis, coordinate);
      let Ok(offset) = fitted::<u64, i64>(distance);
      let Ok(pixel) = fitted::<i64, u32>(start.within_limits_add(offset).clamp(0, limit));
      return pixel;
    }
    let position = u128::from(coordinate.min(buffer_extent));
    let numerator = position.within_limits_multiply(u128::from(extent));
    let rounded = numerator.div_ceil(u128::from(buffer_extent.max(1)));
    let Ok(offset) = fitted::<u128, i64>(rounded);
    let Ok(pixel) = fitted::<i64, u32>(start.within_limits_add(offset).clamp(0, limit));

    pixel
  };

  Ok(first_sample(damage.start)..first_sample(damage.end))
}

/// Invert the renderer's monotone sample map, including fractional viewport
/// origins and rounding. Each probe halves the remaining destination range.
fn first_cropped_sample(axis: &SamplingAxis, coordinate: u32) -> Result<u64, Never> {
  let (mut left, mut right) = (0, axis.length);
  for _ in 0..u64::BITS {
    if left == right {
      break;
    }
    let middle = u64::midpoint(left, right);
    let Ok(sample) = axis.source(middle);
    match sample.cmp(&u64::from(coordinate)) {
      core::cmp::Ordering::Less => left = middle.within_limits_add(1),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => right = middle,
    }
  }
  Ok(left)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::desktop::{BufferUpdate, replace_graphics_frame};
  use console_compositor_wayland_buffers::{Frame, PixelFormat};

  #[test]
  fn moving_the_cursor_does_not_expand_a_sidebar_update_across_the_screen() {
    let Ok(bar) = Bounds::new(2496, 1480, 2560, 1560);
    let Ok(old) = Bounds::new(10_u32, 12, 42, 44);
    let Ok(new) = Bounds::new(22, 18, 54, 50);
    let Ok(cursor) = old.union(new);
    let expected = Some(PixelRegions::Pair([cursor, bar]));
    for parts in [[bar, old, new], [old, bar, new], [old, new, bar]] {
      assert_eq!(SceneDamage::repairs(parts.into_iter()), Ok(expected));
    }
    let pending = Some(PixelRegions::Pair([old, bar]));
    assert_eq!(
      SceneDamage::combine(pending, Some(PixelRegions::One(new))),
      Ok(expected)
    );
  }

  #[test]
  fn three_crossing_repairs_have_one_writer_even_at_the_coordinate_limit() {
    let Ok(vertical) = Bounds::new(10, 0, 20, u32::MAX);
    let Ok(horizontal) = Bounds::new(0, 10, u32::MAX, 20);
    let Ok(middle) = Bounds::new(5, 5, 25, 25);
    let Ok(full) = vertical.union(horizontal);
    let parts = [vertical, horizontal, middle];
    assert_eq!(
      SceneDamage::repairs(parts.into_iter()),
      Ok(Some(PixelRegions::One(full)))
    );
  }

  #[test]
  fn fractional_viewport_damage_covers_exactly_the_visible_samples() {
    for crop in [None, Some((1.25, 4.5)), Some((2.75, 0.25))] {
      let axis = SamplingAxis {
        offset: 2,
        length: 13,
        extent: 7,
        crop,
      };
      for column in 0..7_u32 {
        let projection = AxisProjection {
          logical: 9,
          pixels: 9,
        };
        let Ok(changed) = damage_on_axis(
          projection,
          -2..11,
          7,
          crop,
          column..column.within_limits_add(1),
        );
        for x in 0..9_u32 {
          let Ok(source) = axis.source(u64::from(x));
          assert_eq!(changed.contains(&x), source == u64::from(column));
        }
      }
    }
  }

  #[test]
  fn imported_damage_requires_a_compatible_predecessor_and_clips_both_regions() {
    let mut slot = None;
    let Ok(first) = Bounds::new(0, 0, 1, 1);
    let Ok(second) = Bounds::new(3, 1, 8, 5);
    let Ok(clipped) = Bounds::new(3, 1, 4, 2);
    let pair = Some(PixelRegions::Pair([first, second]));
    let mut commit = |width, format, damage| {
      let next = Frame {
        size: Size { width, height: 2 },
        pixels: Vec::new(),
        format,
      };
      let Ok(result) = replace_graphics_frame(&mut slot, next, damage);
      match result {
        BufferUpdate::Updated(region) => Some(region),
        BufferUpdate::Unchanged => None,
      }
    };
    assert_eq!(commit(4, PixelFormat::Opaque, pair), Some(None));
    assert_eq!(
      commit(4, PixelFormat::Opaque, pair),
      Some(Some(PixelRegions::Pair([first, clipped])))
    );
    assert_eq!(commit(5, PixelFormat::Opaque, pair), Some(None));
    assert_eq!(commit(5, PixelFormat::Premultiplied, pair), Some(None));
    assert_eq!(commit(5, PixelFormat::Premultiplied, None), Some(None));
  }
}
