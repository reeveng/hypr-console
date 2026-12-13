//! Nearest-neighbor sampling of packed pixels into part of a strided image.

use alloc::vec::Vec;
use console_core_geometry::{Bounds, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, indices, toward_zero_u32};
use console_core_pixel_buffers::{BYTES_PER_PIXEL, PixelTarget, RowLayout, RowLayoutError};
use console_core_screen_orientation::PictureTransform;

#[derive(Clone, Copy)]
pub enum SourceAlpha {
  Opaque,
  Premultiplied,
}

#[derive(Clone, Copy)]
pub struct CompositeSource<'pixels> {
  pub pixels: &'pixels [u8],
  pub size: Size<u32>,
  pub transform: PictureTransform,
  pub crop: Option<Rectangle<f64>>,
  pub alpha: SourceAlpha,
}

#[doc = "Paint packed four-channel pixels over an opaque image with the same channel order. `placement` gives the full destination rectangle and `clip` limits writes. Samples are selected at the leading edges of pixels in `placement`, so partial redraws sample the same pixels. Layout errors are detected before any writes. Row padding is preserved."]
pub fn composite_nearest(
  source: CompositeSource<'_>,
  target: PixelTarget<'_>,
  placement: Bounds<i64>,
  clip: Bounds<u32>,
) -> Result<(), RowLayoutError> {
  let clip_in_target = Bounds {
    x0: i64::from(clip.x0),
    y0: i64::from(clip.y0),
    x1: i64::from(clip.x1.min(target.size.width)),
    y1: i64::from(clip.y1.min(target.size.height)),
  };
  let Ok(visible) = placement.intersect(clip_in_target);
  let Ok(size) = visible.size();
  let (width, height) = match (size.width, size.height) {
    (0, _) | (_, 0) => return Ok(()),
    (width, height) => (width, height),
  };

  let source_stride = i64::from(source.size.width).wrapping_mul(i64::from(BYTES_PER_PIXEL));
  let source_rows = RowLayout::new(
    Size {
      width: source_stride.unsigned_abs(),
      height: u64::from(source.size.height),
    },
    0,
    source_stride,
  )?;
  source_rows.validate_len(source.pixels.len())?;

  let stride = u64::from(target.stride);
  let bytes = u64::from(BYTES_PER_PIXEL);
  let target_rows = RowLayout::new(
    Size {
      width: u64::from(target.size.width).wrapping_mul(bytes),
      height: u64::from(target.size.height),
    },
    0,
    i64::from(target.stride),
  )?;
  target_rows.validate_len(target.bytes.len())?;

  let Ok(left) = fitted::<i64, u64>(visible.x0);
  let Ok(top) = fitted::<i64, u64>(visible.y0);
  let Ok(columns) = fitted::<i64, u64>(width);
  let Ok(rows) = fitted::<i64, u64>(height);
  let first = top
    .wrapping_mul(stride)
    .wrapping_add(left.wrapping_mul(bytes));
  let visible_rows = RowLayout::new(
    Size {
      width: columns.wrapping_mul(bytes),
      height: rows,
    },
    first,
    i64::from(target.stride),
  )?;
  let destination = visible_rows.rows_mut(target.bytes)?;
  let Ok(upright) = source.transform.picture_size(source.size);
  let horizontal = SamplingAxis {
    offset: visible.x0.abs_diff(placement.x0),
    length: placement.x1.abs_diff(placement.x0),
    extent: upright.width,
    crop: source.crop.map(|area| (area.origin.x, area.size.width)),
  };
  let vertical = SamplingAxis {
    offset: visible.y0.abs_diff(placement.y0),
    length: placement.y1.abs_diff(placement.y0),
    extent: upright.height,
    crop: source.crop.map(|area| (area.origin.y, area.size.height)),
  };
  let Ok(samples) = horizontal.columns(columns);

  match source.alpha {
    SourceAlpha::Opaque => {
      composite_rows(source, source_rows, destination, vertical, &samples, opaque)
    }
    SourceAlpha::Premultiplied => {
      composite_rows(source, source_rows, destination, vertical, &samples, over)
    }
  }
}

pub struct SamplingAxis {
  pub offset: u64,
  pub length: u64,
  pub extent: u32,
  pub crop: Option<(f64, f64)>,
}

enum Columns {
  Consecutive { first: u64, end: u64 },
  Sampled(Vec<u64>),
}

impl SamplingAxis {
  fn columns(&self, visible: u64) -> Result<Columns, Never> {
    Ok(match (self.crop, self.length == u64::from(self.extent)) {
      (None, true) => Columns::Consecutive {
        first: self.offset,
        end: self.offset.saturating_add(visible),
      },
      (None, false) | (Some(_), _) => Columns::Sampled(
        (0..visible)
          .map(|column| {
            let Ok(sample) = self.source(column);
            sample
          })
          .collect(),
      ),
    })
  }

  pub fn source(&self, offset: u64) -> Result<u64, Never> {
    let position = self.offset.saturating_add(offset);
    let length = self.length.max(1);
    let last = self.extent.saturating_sub(1);

    match self.crop {
      Some((start, width)) => {
        let Ok(distance) = position.float();
        let Ok(span) = length.float();
        let Ok(sample) = toward_zero_u32(start + width * (distance / span));

        Ok(u64::from(sample.min(last)))
      }
      None => {
        let numerator = u128::from(position).wrapping_mul(u128::from(self.extent));

        match numerator.checked_div(u128::from(length)) {
          Some(sample) => fitted(sample.min(u128::from(last))),
          None => Ok(0),
        }
      }
    }
  }
}

fn composite_rows<'pixels>(
  source: CompositeSource<'_>,
  layout: RowLayout,
  destinations: impl Iterator<Item = &'pixels mut [u8]>,
  vertical: SamplingAxis,
  columns: &Columns,
  write: impl Fn(&mut [u8; 4], [u8; 4]) -> Result<(), Never>,
) -> Result<(), RowLayoutError> {
  match source.transform {
    PictureTransform::NORMAL => {}
    _transformed => return composite_transformed(source, destinations, vertical, columns, write),
  }

  for (row, pixels) in (0..).zip(destinations) {
    let Ok(source_row) = vertical.source(row);
    let line = layout.row(source.pixels, source_row)?;
    let (front, _) = line.as_chunks::<4>();
    let (back, _) = pixels.as_chunks_mut::<4>();

    match columns {
      Columns::Consecutive { first, end } => {
        let Ok(range) = indices(*first..*end);
        let visible = front.get(range).ok_or(RowLayoutError::Bounds)?;

        for (pixel, &sample) in back.iter_mut().zip(visible) {
          let Ok(()) = write(pixel, sample);
        }
      }
      Columns::Sampled(samples) => {
        for (pixel, &column) in back.iter_mut().zip(samples) {
          let Ok(source_column) = index(column);
          let sample = front.get(source_column).ok_or(RowLayoutError::Bounds)?;
          let Ok(()) = write(pixel, *sample);
        }
      }
    }
  }

  Ok(())
}

fn composite_transformed<'pixels>(
  source: CompositeSource<'_>,
  destinations: impl Iterator<Item = &'pixels mut [u8]>,
  vertical: SamplingAxis,
  columns: &Columns,
  write: impl Fn(&mut [u8; 4], [u8; 4]) -> Result<(), Never>,
) -> Result<(), RowLayoutError> {
  let (front, _) = source.pixels.as_chunks::<4>();
  let width = u64::from(source.size.width);
  let (consecutive, sampled) = match columns {
    Columns::Consecutive { first, end } => (*first..*end, [].as_slice()),
    Columns::Sampled(samples) => (0..0, samples.as_slice()),
  };

  for (row, pixels) in (0..).zip(destinations) {
    let Ok(height) = vertical.source(row);
    let Ok(y) = fitted::<u64, u32>(height);
    let (back, _) = pixels.as_chunks_mut::<4>();
    let positions = consecutive.clone().chain(sampled.iter().copied());

    for (pixel, column) in back.iter_mut().zip(positions) {
      let Ok(x) = fitted::<u64, u32>(column);
      let Ok(stored) = source
        .transform
        .pixel_on_storage(source.size, Point { x, y });
      let offset = u64::from(stored.y)
        .wrapping_mul(width)
        .wrapping_add(u64::from(stored.x));
      let Ok(position) = index(offset);
      let sample = front.get(position).ok_or(RowLayoutError::Bounds)?;
      let Ok(()) = write(pixel, *sample);
    }
  }

  Ok(())
}

#[inline]
fn opaque(destination: &mut [u8; 4], [first, second, third, _]: [u8; 4]) -> Result<(), Never> {
  *destination = [first, second, third, 255];

  Ok(())
}

#[inline]
fn over(destination: &mut [u8; 4], [first, second, third, alpha]: [u8; 4]) -> Result<(), Never> {
  match alpha {
    u8::MAX => return opaque(destination, [first, second, third, alpha]),
    0..=254 => {}
  }

  let [back_first, back_second, back_third, _] = *destination;
  let inverse = u16::from(u8::MAX.saturating_sub(alpha));
  let blend = |back, front| {
    let contribution = u16::from(back)
      .wrapping_mul(inverse)
      .wrapping_add(127)
      .wrapping_div(255);
    let Ok(channel) = fitted::<u16, u8>(contribution);

    u8::saturating_add(front, channel)
  };
  *destination = [
    blend(back_first, first),
    blend(back_second, second),
    blend(back_third, third),
    255,
  ];

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_screen_orientation::{Reflection, Transform};

  const DISPLAY_ORDERS: [(Transform, Reflection, [u8; 6]); 8] = [
    (Transform::Normal, Reflection::None, [1, 2, 3, 4, 5, 6]),
    (Transform::Degrees90, Reflection::None, [4, 1, 5, 2, 6, 3]),
    (Transform::Degrees180, Reflection::None, [6, 5, 4, 3, 2, 1]),
    (Transform::Degrees270, Reflection::None, [3, 6, 2, 5, 1, 4]),
    (
      Transform::Normal,
      Reflection::AcrossVerticalAxis,
      [3, 2, 1, 6, 5, 4],
    ),
    (
      Transform::Degrees90,
      Reflection::AcrossVerticalAxis,
      [1, 4, 2, 5, 3, 6],
    ),
    (
      Transform::Degrees180,
      Reflection::AcrossVerticalAxis,
      [4, 5, 6, 1, 2, 3],
    ),
    (
      Transform::Degrees270,
      Reflection::AcrossVerticalAxis,
      [6, 3, 5, 2, 4, 1],
    ),
  ];

  #[test]
  fn all_picture_transforms_address_the_original_buffer_in_display_order()
  -> Result<(), RowLayoutError> {
    let size = Size {
      width: 3,
      height: 2,
    };
    let source = [1, 2, 3, 4, 5, 6].map(|value| [value, 0, 0, 0]);

    for (rotation, reflection, expected) in DISPLAY_ORDERS {
      let transform = PictureTransform {
        rotation,
        reflection,
      };
      let Ok(upright) = transform.picture_size(size);
      let mut pixels = [0; 24];
      let target = PixelTarget {
        bytes: &mut pixels,
        size: upright,
        stride: upright.width.saturating_mul(4),
      };
      let placement = Bounds {
        x0: 0,
        y0: 0,
        x1: i64::from(upright.width),
        y1: i64::from(upright.height),
      };
      let clip = Bounds {
        x0: 0,
        y0: 0,
        x1: upright.width,
        y1: upright.height,
      };
      let image = CompositeSource {
        pixels: source.as_flattened(),
        size,
        transform,
        crop: None,
        alpha: SourceAlpha::Opaque,
      };

      composite_nearest(image, target, placement, clip)?;

      assert_eq!(
        pixels.as_slice(),
        expected.map(|value| [value, 0, 0, 255]).as_flattened()
      );
    }

    Ok(())
  }

  #[test]
  fn an_offset_clip_uses_the_full_placement_and_preserves_odd_row_padding()
  -> Result<(), RowLayoutError> {
    let source = CompositeSource {
      transform: PictureTransform::NORMAL,
      pixels: &[10, 0, 0, 0, 20, 0, 0, 0, 30, 0, 0, 0, 40, 0, 0, 0],
      size: Size {
        width: 2,
        height: 2,
      },
      crop: None,
      alpha: SourceAlpha::Opaque,
    };
    let mut bytes = [99; 25];
    let target = PixelTarget {
      bytes: &mut bytes,
      size: Size {
        width: 3,
        height: 2,
      },
      stride: 13,
    };
    let placement = Bounds {
      x0: -1,
      y0: 0,
      x1: 3,
      y1: 2,
    };
    let clip = Bounds {
      x0: 1,
      y0: 0,
      x1: 3,
      y1: 2,
    };

    composite_nearest(source, target, placement, clip)?;

    assert_eq!(
      bytes,
      [
        99, 99, 99, 99, 20, 0, 0, 255, 20, 0, 0, 255, 99, 99, 99, 99, 99, 40, 0, 0, 255, 40, 0,
        0, 255
      ]
    );
    Ok(())
  }

  #[test]
  fn a_short_source_or_target_leaves_the_entire_destination_untouched() -> Result<(), Never> {
    let size = Size {
      width: 1,
      height: 2,
    };
    let placement = Bounds {
      x0: 0,
      y0: 0,
      x1: 1,
      y1: 2,
    };
    let clip = Bounds {
      x0: 0,
      y0: 0,
      x1: size.width,
      y1: size.height,
    };
    let source = CompositeSource {
      transform: PictureTransform::NORMAL,
      pixels: &[30, 0, 0, 255, 40, 0, 0, 255],
      size,
      crop: None,
      alpha: SourceAlpha::Premultiplied,
    };
    let mut complete = [99; 8];
    let mut incomplete = [99; 7];

    let short_target = PixelTarget {
      bytes: &mut incomplete,
      size,
      stride: 4,
    };
    assert_eq!(
      composite_nearest(source, short_target, placement, clip),
      Err(RowLayoutError::Bounds)
    );
    assert_eq!(incomplete, [99; 7]);

    let target = PixelTarget {
      bytes: &mut complete,
      size,
      stride: 4,
    };
    let short = CompositeSource {
      pixels: &[30, 0, 0, 255],
      ..source
    };
    assert_eq!(
      composite_nearest(short, target, placement, clip),
      Err(RowLayoutError::Bounds)
    );
    assert_eq!(complete, [99; 8]);

    Ok(())
  }
}
