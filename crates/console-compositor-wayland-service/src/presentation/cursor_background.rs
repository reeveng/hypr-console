//! Save and restore scene pixels covered by a software cursor.

use super::{
  DEFAULT_CURSOR_SIZE, FrameLayout, INVALID_SCANOUT, PIXEL_BYTES, default_cursor_position,
};
use crate::desktop::CursorImage;
use console_compositor_core::output::OutputGeometry;
use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Bounds, PixelRegions, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_pixel_buffers::{RowLayout, RowLayoutError};
use std::cmp::Ordering;
use std::io;

pub(super) enum CursorUpdate {
  Repaint,
  Preserve,
}

impl CursorUpdate {
  pub(super) fn stationary(pictures: PixelRegions, cursor: Bounds<u32>) -> Result<Self, Never> {
    let Ok(parts) = pictures.parts();

    for &area in parts {
      let Ok(overlap) = cursor.intersect(area);
      let Ok(size) = overlap.size();

      match (size.width, size.height) {
        (0, _) | (_, 0) => {}
        (1.., 1..) => return Ok(Self::Repaint),
      }
    }

    Ok(Self::Preserve)
  }
}

#[derive(Default)]
pub(super) struct CursorBackground {
  area: Option<Rectangle<u32>>,
  pixels: Vec<u8>,
}

impl CursorBackground {
  pub(super) const fn area(&self) -> Result<Option<Rectangle<u32>>, Never> {
    Ok(self.area)
  }

  pub(super) fn reserve(&mut self, area: Option<Rectangle<u32>>) -> io::Result<()> {
    let region = match area {
      Some(region) => region,
      None => return Ok(()),
    };
    let Ok(size) = byte_size(region);
    let bytes = size.width.within_limits_multiply(size.height);
    let pool_limit = u64::from(i32::MAX.cast_unsigned());

    match bytes.cmp(&pool_limit) {
      Ordering::Greater => return Err(io::Error::other(INVALID_SCANOUT)),
      Ordering::Less | Ordering::Equal => {}
    }

    let Ok(length) = index(bytes);

    self
      .pixels
      .try_reserve_exact(
        length
          .within_limits_subtract(self.pixels.len())
          .min(const { 2_147_483_647 }),
      )
      .map_err(io::Error::other)
  }

  pub(super) fn save(
    &mut self,
    pixels: &mut [u8],
    picture: FrameLayout,
    area: Option<Rectangle<u32>>,
  ) -> Result<(), Never> {
    self.area = None;
    self.pixels.clear();
    let region = match area {
      Some(region) => region,
      None => return Ok(()),
    };
    let rows = match picture_rows(pixels, picture, region) {
      Ok(rows) => rows,
      Err(fault) => {
        console_core_logging::warn!(
          "compositor: could not save the cursor background: {fault:?}"
        );
        return Ok(());
      }
    };

    for row in rows {
      self.pixels.extend_from_slice(row);
    }

    self.area = Some(region);

    Ok(())
  }

  pub(super) fn restore(&mut self, pixels: &mut [u8], picture: FrameLayout) -> Result<(), Never> {
    let region = match self.area.take() {
      Some(saved) => saved,
      None => return Ok(()),
    };
    self.restore_with_region(pixels, picture, region)
  }

  fn restore_with_region(
    &mut self,
    pixels: &mut [u8],
    picture: FrameLayout,
    region: Rectangle<u32>,
  ) -> Result<(), Never> {
    let Ok(size) = byte_size(region);
    let stride = i64::from(region.size.width).within_limits_multiply(i64::from(PIXEL_BYTES));
    let saved = RowLayout::new(size, 0, stride).and_then(|packed| packed.rows(&self.pixels));
    let destination = picture_rows(pixels, picture, region);
    let (to, from) = match (destination, saved) {
      (Ok(to), Ok(from)) => (to, from),
      (Err(fault), _) | (_, Err(fault)) => {
        console_core_logging::warn!(
          "compositor: could not restore the cursor background: {fault:?}"
        );
        return Ok(());
      }
    };

    for (row, saved_row) in to.zip(from) {
      let (row_pixels, _) = row.as_chunks_mut::<4>();
      let (samples, _) = saved_row.as_chunks::<4>();

      for (target, sample) in row_pixels.iter_mut().zip(samples) {
        *target = *sample;
      }
    }

    Ok(())
  }
}

pub(super) fn cursor_area(
  geometry: OutputGeometry,
  cursor: CursorImage<'_>,
) -> Result<Option<Rectangle<u32>>, Never> {
  match cursor {
    CursorImage::Hidden => Ok(None),
    CursorImage::Surface(picture) => geometry.pixel_region(picture.area),
    CursorImage::Themed(area, _) => geometry.pixel_region(area),
    CursorImage::Default(position) => {
      let extent = geometry.pixels;
      let Ok(origin) = default_cursor_position(geometry.logical, extent, position);

      Ok(origin.and_then(|top_left| {
        let width = DEFAULT_CURSOR_SIZE
          .width
          .min(extent.width.within_limits_subtract(top_left.x));
        let height = DEFAULT_CURSOR_SIZE
          .height
          .min(extent.height.within_limits_subtract(top_left.y));

        matches!((width, height), (1.., 1..)).then_some(Rectangle {
          origin: top_left,
          size: Size { width, height },
        })
      }))
    }
  }
}

pub(super) fn picture_rows(
  pixels: &mut [u8],
  picture: FrameLayout,
  area: Rectangle<u32>,
) -> Result<impl Iterator<Item = &mut [u8]>, RowLayoutError> {
  let Ok(end) = area.end();

  match (
    end.x.cmp(&picture.extent.width),
    end.y.cmp(&picture.extent.height),
  ) {
    (Ordering::Greater, _) | (_, Ordering::Greater) => return Err(RowLayoutError::Bounds),
    (Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => {}
  }

  let right = u64::from(end.x).within_limits_multiply(u64::from(PIXEL_BYTES));

  let size = picture_rows_size(picture, area, right)?;
  let top = u64::from(area.origin.y).within_limits_multiply(u64::from(picture.pitch));
  let left = u64::from(area.origin.x).within_limits_multiply(u64::from(PIXEL_BYTES));
  let start = top.checked_add(left).ok_or(RowLayoutError::Bounds)?;
  let layout = RowLayout::new(size, start, i64::from(picture.pitch))?;

  layout.rows_mut(pixels)
}

fn picture_rows_size(
  picture: FrameLayout,
  area: Rectangle<u32>,
  right: u64,
) -> Result<Size<u64>, RowLayoutError> {
  match right.cmp(&u64::from(picture.pitch)) {
    Ordering::Greater => return Err(RowLayoutError::Stride),
    Ordering::Equal | Ordering::Less => {}
  }

  let Ok(size) = byte_size(area);
  Ok(size)
}

fn byte_size(area: Rectangle<u32>) -> Result<Size<u64>, Never> {
  Ok(Size {
    width: u64::from(area.size.width).within_limits_multiply(u64::from(PIXEL_BYTES)),
    height: u64::from(area.size.height),
  })
}
