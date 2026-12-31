//! Find the part of an output affected by changes to its paint order or pictures.

use super::{Border, PictureRevision, SceneRevision};
use console_compositor_core::output::{AxisProjection, OutputGeometry};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, PixelRegions, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_screen_orientation::PictureTransform;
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
  PixelRegions::collect(old.iter().chain(new).flat_map(|picture| {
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

    let Ok(combined) = combine_changes(accumulated, change);
    accumulated = combined;
  }

  Ok(accumulated)
}

fn combine_changes(
  previous: Option<PixelRegions>,
  change: Option<PixelRegions>,
) -> Result<Option<PixelRegions>, Never> {
  match (previous, change) {
    (Some(earlier), Some(next)) => {
      let Ok(combined) = earlier.union(next);
      Ok(Some(combined))
    }
    (None, Some(next)) => Ok(Some(next)),
    (Some(earlier), None) => Ok(Some(earlier)),
    (None, None) => Ok(None),
  }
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
    let Ok(partial) = self.incremental_bounds_from(previous, origin, geometry);

    match partial {
      Some(regions) => Ok(Some(regions)),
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

  fn incremental_bounds_from(
    &self,
    previous: &Self,
    offset: Point<i32>,
    geometry: OutputGeometry,
  ) -> Result<Option<PixelRegions>, Never> {
    let same_placement = match Equality::from(
      (
        &self.surface,
        &self.area,
        &self.transform,
        &self.source,
        &self.border,
        &self.buffer_size,
        &self.revision,
        &self.transform,
      ) == (
        &previous.surface,
        &previous.area,
        &previous.transform,
        &previous.source,
        &previous.border,
        &previous.buffer_size,
        &previous.revision.wrapping_add(1),
        &PictureTransform::NORMAL,
      ),
    ) {
      Equality::Equal => Equality::from(self.source.is_none()),
      Equality::Unequal => Equality::Unequal,
    };

    match same_placement {
      Equality::Unequal => return Ok(None),
      Equality::Equal => {}
    }

    self.finish_damage(offset, geometry)
  }

  fn finish_damage(
    &self,
    offset: Point<i32>,
    geometry: OutputGeometry,
  ) -> Result<Option<PixelRegions>, Never> {
    let damage = match self.damage {
      Some(regions) => regions,
      None => return Ok(None),
    };
    let Ok(parts) = damage.parts();
    let local_area = Rectangle {
      origin: Point {
        x: self.area.origin.x.within_limits_subtract(offset.x),
        y: self.area.origin.y.within_limits_subtract(offset.y),
      },
      ..self.area
    };
    let Ok(placement) = local_area.bounds();
    PixelRegions::collect(parts.iter().map(|region| {
      let Ok(x) = damage_on_axis(
        AxisProjection {
          logical: geometry.logical.width,
          pixels: geometry.pixels.width,
        },
        placement.x0..placement.x1,
        self.buffer_size.width,
        region.x0..region.x1,
      );
      let Ok(y) = damage_on_axis(
        AxisProjection {
          logical: geometry.logical.height,
          pixels: geometry.pixels.height,
        },
        placement.y0..placement.y1,
        self.buffer_size.height,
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
  damage: Range<u32>,
) -> Result<Range<u32>, Never> {
  let Ok(start) = projection.edge(placement.start);
  let Ok(end) = projection.edge(placement.end);
  let extent = end.within_limits_subtract(start).max(0).unsigned_abs();
  let limit = i64::from(projection.pixels);

  let first_sample = |coordinate: u32| {
    let position = u128::from(coordinate.min(buffer_extent));
    let numerator = position.within_limits_multiply(u128::from(extent));
    let rounded = numerator.div_ceil(u128::from(buffer_extent.max(1)));
    let Ok(offset) = fitted::<u128, i64>(rounded);
    let Ok(pixel) = fitted::<i64, u32>(start.within_limits_add(offset).clamp(0, limit));

    pixel
  };

  Ok(first_sample(damage.start)..first_sample(damage.end))
}
