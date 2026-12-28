//! Nearest-neighbor sampling of packed pixels into part of a strided image.

use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Bounds, Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, indices, toward_zero_u32};
use console_core_pixel_buffers::{BYTES_PER_PIXEL, PixelTarget, RowLayout, RowLayoutError};
use console_core_screen_orientation::PictureTransform;

#[derive(Clone, Copy)]
pub enum SourceAlpha {
  Opaque,
  Premultiplied,
  #[doc = "Replace the visible region with the source over this opaque color in buffer channel order."]
  PremultipliedOn([u8; 3]),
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
  let (stride, bytes) = composite_nearest_stride(source, &target, &source_rows)?;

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
      composite_rows_opaque(source, source_rows, destination, vertical, &samples)
    }
    SourceAlpha::Premultiplied => {
      composite_rows_premultiplied(source, source_rows, destination, vertical, &samples, None)
    }
    SourceAlpha::PremultipliedOn([c0, c1, c2]) => {
      let color = [c0, c1, c2, u8::MAX];
      composite_rows_premultiplied(
        source,
        source_rows,
        destination,
        vertical,
        &samples,
        Some(color),
      )
    }
  }
}

fn composite_nearest_stride(
  source: CompositeSource<'_>,
  target: &PixelTarget<'_>,
  source_rows: &RowLayout,
) -> Result<(u64, u64), RowLayoutError> {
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
  Ok((stride, bytes))
}

pub struct SamplingAxis {
  pub offset: u64,
  pub length: u64,
  pub extent: u32,
  pub crop: Option<(f64, f64)>,
}

enum Columns {
  Consecutive { first: u64, end: u64 },
  Strided { first: u64, step: u64 },
  Sampled(Vec<u64>),
}

impl SamplingAxis {
  fn columns(&self, visible: u64) -> Result<Columns, Never> {
    let extent = match self.crop {
      Some(crop) => {
        return Ok(Columns::Sampled(
          (0..visible)
            .map(|column| {
              let Ok(sample) = self.cropped_sample(column, crop);

              sample
            })
            .collect(),
        ));
      }
      None => u64::from(self.extent),
    };

    match self.length.cmp(&extent) {
      core::cmp::Ordering::Equal => {
        return Ok(Columns::Consecutive {
          first: self.offset,
          end: self.offset.within_limits_add(visible),
        });
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    }

    let Ok(exact_stride) = self.columns_exact_stride(extent);

    self.columns_with_exact_stride(visible, exact_stride)
  }

  fn columns_exact_stride(&self, extent: u64) -> Result<Option<u64>, Never> {
    Ok(match extent.checked_rem(self.length) {
      Some(0) => extent.checked_div(self.length),
      Some(_) | None => None,
    })
  }

  fn columns_with_exact_stride(
    &self,
    visible: u64,
    exact_stride: Option<u64>,
  ) -> Result<Columns, Never> {
    match exact_stride {
      Some(step @ 2..) => {
        return Ok(Columns::Strided {
          first: self.offset.within_limits_multiply(step),
          step,
        });
      }
      Some(0..=1) | None => {}
    }

    Ok(Columns::Sampled(
      (0..visible)
        .map(|column| {
          let Ok(sample) = self.uncropped_sample(column);

          sample
        })
        .collect(),
    ))
  }

  pub fn source(&self, offset: u64) -> Result<u64, Never> {
    match self.crop {
      Some(crop) => self.cropped_sample(offset, crop),
      None => self.uncropped_sample(offset),
    }
  }

  fn cropped_sample(&self, offset: u64, (start, width): (f64, f64)) -> Result<u64, Never> {
    let position = self.offset.within_limits_add(offset);
    let length = self.length.max(1);
    let last = self.extent.within_limits_subtract(1);
    let Ok(distance) = position.float();
    let Ok(span) = length.float();
    let Ok(sample) = toward_zero_u32(start + width * (distance / span));

    Ok(u64::from(sample.min(last)))
  }

  fn uncropped_sample(&self, offset: u64) -> Result<u64, Never> {
    let position = self.offset.within_limits_add(offset);

    match self.length.cmp(&u64::from(self.extent)) {
      core::cmp::Ordering::Equal => {
        return Ok(position.min(u64::from(self.extent.within_limits_subtract(1))));
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    }

    let length = self.length.max(1);
    let last = self.extent.within_limits_subtract(1);
    let numerator = u128::from(position).wrapping_mul(u128::from(self.extent));

    match numerator.checked_div(u128::from(length)) {
      Some(sample) => fitted(sample.min(u128::from(last))),
      None => Ok(0),
    }
  }
}

fn composite_rows_opaque<'pixels>(
  source: CompositeSource<'_>,
  layout: RowLayout,
  destinations: impl Iterator<Item = &'pixels mut [u8]>,
  vertical: SamplingAxis,
  columns: &Columns,
) -> Result<(), RowLayoutError> {
  match source.transform {
    PictureTransform::NORMAL => {}
    _transformed => {
      return composite_transformed(source, destinations, vertical, columns, opaque);
    }
  }

  let mut previous: Option<(u64, &[u8])> = None;

  for (row, pixels) in (0..).zip(destinations) {
    let Ok(source_row) = vertical.source(row);

    match previous.reject(|(sample, _)| *sample != source_row) {
      Some((_, painted)) => {
        #[cfg_attr(
          dylint_lib = "explicit056_no_hidden_panic_api",
          expect(
            explicit056_no_hidden_panic_api,
            reason = "Both rows come from the same clipped RowLayout with equal widths"
          )
        )]
        pixels.copy_from_slice(painted);
        continue;
      }
      None => {}
    }

    let line = layout.row(source.pixels, source_row)?;
    let (front, _) = line.as_chunks::<4>();
    let (back, _) = pixels.as_chunks_mut::<4>();

    match columns {
      Columns::Consecutive { first, end } => {
        let Ok(range) = indices(*first..*end);
        let visible = front.get(range).ok_or(RowLayoutError::Bounds)?;

        for (pixel, &sample) in back.iter_mut().zip(visible) {
          let Ok(()) = opaque(pixel, sample);
        }
      }
      Columns::Strided { first, step } => {
        let Ok(start) = index(*first);
        let Ok(stride) = index(*step);
        let tail = front.get(start..).ok_or(RowLayoutError::Bounds)?;

        for (pixel, chunk) in back.iter_mut().zip(tail.chunks(stride.max(1))) {
          let &sample = chunk.first().ok_or(RowLayoutError::Bounds)?;
          let Ok(()) = opaque(pixel, sample);
        }
      }
      Columns::Sampled(samples) => {
        for (pixel, &source_column) in back.iter_mut().zip(samples) {
          let Ok(position) = index(source_column);
          let &sample = front.get(position).ok_or(RowLayoutError::Bounds)?;
          let Ok(()) = opaque(pixel, sample);
        }
      }
    }

    previous = Some((source_row, pixels));
  }

  Ok(())
}

fn composite_rows_premultiplied<'pixels>(
  source: CompositeSource<'_>,
  layout: RowLayout,
  destinations: impl Iterator<Item = &'pixels mut [u8]>,
  vertical: SamplingAxis,
  columns: &Columns,
  background: Option<[u8; 4]>,
) -> Result<(), RowLayoutError> {
  let write = |pixel: &mut [u8; 4], sample| {
    match background {
      Some(color) => *pixel = color,
      None => {}
    }

    over(pixel, sample)
  };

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
        let (src_blocks, src_tail) = visible.as_chunks::<8>();
        let (dst_blocks, dst_tail) = back.as_chunks_mut::<8>();

        for (dst_block, src_block) in dst_blocks.iter_mut().zip(src_blocks) {
          let Ok(()) = over_block(dst_block, src_block, background);
        }

        for (pixel, &sample) in dst_tail.iter_mut().zip(src_tail) {
          let Ok(()) = write(pixel, sample);
        }
      }
      Columns::Strided { first, step } => {
        let Ok(start) = index(*first);
        let Ok(stride) = index(*step);
        let tail = front.get(start..).ok_or(RowLayoutError::Bounds)?;

        for (pixel, chunk) in back.iter_mut().zip(tail.chunks(stride.max(1))) {
          let &sample = chunk.first().ok_or(RowLayoutError::Bounds)?;
          let Ok(()) = write(pixel, sample);
        }
      }
      Columns::Sampled(samples) => {
        for (pixel, &source_column) in back.iter_mut().zip(samples) {
          let Ok(position) = index(source_column);
          let &sample = front.get(position).ok_or(RowLayoutError::Bounds)?;
          let Ok(()) = write(pixel, sample);
        }
      }
    }
  }

  Ok(())
}

#[doc = "Blend eight packed pixels. For a byte product p, adding 128 to p and then adding the high byte of that sum before shifting rounds p / 255 exactly."]
#[inline(always)]
fn over_block(
  destination: &mut [[u8; 4]; 8],
  source: &[[u8; 4]; 8],
  background: Option<[u8; 4]>,
) -> Result<(), Never> {
  let [
    [_, _, _, a0],
    [_, _, _, a1],
    [_, _, _, a2],
    [_, _, _, a3],
    [_, _, _, a4],
    [_, _, _, a5],
    [_, _, _, a6],
    [_, _, _, a7],
  ] = *source;
  let minimum = a0.min(a1).min(a2.min(a3)).min(a4.min(a5).min(a6.min(a7)));
  let any_alpha = a0 | a1 | a2 | a3 | a4 | a5 | a6 | a7;

  match (minimum, any_alpha) {
    (u8::MAX, _) => *destination = *source,
    (_, 0) => match background {
      Some(color) => destination.fill(color),
      None => {}
    },
    (_, _) => {
      let Ok(mut blended) = over_block_blended(destination, source, background);

      match minimum {
        0 => {}
        1.. => {
          for [_, _, _, alpha] in &mut blended {
            *alpha = u8::MAX;
          }

          *destination = blended;
          return Ok(());
        }
      }

      let Ok(()) = over_block_pixel(destination, source, blended);
    }
  }

  Ok(())
}

#[inline(always)]
fn over_block_blended(
  destination: &mut [[u8; 4]; 8],
  source: &[[u8; 4]; 8],
  background: Option<[u8; 4]>,
) -> Result<[[u8; 4]; 8], Never> {
  match background {
    Some(color) => destination.fill(color),
    None => {}
  }

  let inverse = source.map(|[_, _, _, alpha]| [u8::MAX.wrapping_sub(alpha); 4]);
  let mut blended = *destination;

  for ((channel, &front), &weight) in blended
    .as_flattened_mut()
    .iter_mut()
    .zip(source.as_flattened())
    .zip(inverse.as_flattened())
  {
    let product = u16::from(*channel).wrapping_mul(u16::from(weight));
    let rounded = product.wrapping_add(128);
    let contribution = rounded
      .wrapping_add(rounded.wrapping_shr(8))
      .wrapping_shr(8);
    let Ok(back) = fitted::<u16, u8>(contribution);
    *channel = front.within_limits_add(back);
  }

  Ok(blended)
}

#[inline(always)]
fn over_block_pixel(
  destination: &mut [[u8; 4]; 8],
  source: &[[u8; 4]; 8],
  blended: [[u8; 4]; 8],
) -> Result<(), Never> {
  for ((pixel, [first, second, third, _]), [_, _, _, alpha]) in
    destination.iter_mut().zip(blended).zip(*source)
  {
    match alpha {
      0 => {}
      1.. => *pixel = [first, second, third, u8::MAX],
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
  let sample_at = |column, y| {
    let Ok(x) = fitted::<u64, u32>(column);
    let Ok(stored) = source
      .transform
      .pixel_on_storage(source.size, Point { x, y });
    let offset = u64::from(stored.y)
      .wrapping_mul(width)
      .wrapping_add(u64::from(stored.x));
    let Ok(position) = index(offset);

    front.get(position).copied().ok_or(RowLayoutError::Bounds)
  };

  for (row, pixels) in (0..).zip(destinations) {
    let Ok(height) = vertical.source(row);
    let Ok(y) = fitted::<u64, u32>(height);
    let (back, _) = pixels.as_chunks_mut::<4>();

    match columns {
      Columns::Consecutive { first, end } => {
        for (pixel, column) in back.iter_mut().zip(*first..*end) {
          let sample = sample_at(column, y)?;
          let Ok(()) = write(pixel, sample);
        }
      }
      Columns::Strided { first, step } => {
        let mut column = *first;

        for pixel in back.iter_mut() {
          let sample = sample_at(column, y)?;
          let Ok(()) = write(pixel, sample);
          column = column.within_limits_add(*step);
        }
      }
      Columns::Sampled(samples) => {
        for (pixel, &column) in back.iter_mut().zip(samples) {
          let sample = sample_at(column, y)?;
          let Ok(()) = write(pixel, sample);
        }
      }
    }
  }

  Ok(())
}

#[inline]
fn opaque(destination: &mut [u8; 4], sample: [u8; 4]) -> Result<(), Never> {
  const ALPHA: u32 = u32::from_le_bytes([0, 0, 0, 255]);
  *destination = (u32::from_le_bytes(sample) | ALPHA).to_le_bytes();

  Ok(())
}

#[inline]
fn over(destination: &mut [u8; 4], sample: [u8; 4]) -> Result<(), Never> {
  let [first, second, third, alpha] = sample;

  match alpha {
    u8::MAX => {
      *destination = sample;

      return Ok(());
    }
    0 => return Ok(()),
    1..=254 => {}
  }

  let [back_first, back_second, back_third, _] = *destination;
  let inverse = u16::from(u8::MAX.within_limits_subtract(alpha));
  let blend = |back, front| {
    let contribution = u16::from(back)
      .wrapping_mul(inverse)
      .wrapping_add(127)
      .wrapping_div(255);
    let Ok(channel) = fitted::<u16, u8>(contribution);

    u8::within_limits_add(front, channel)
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
  use console_core_arithmetic::WithinLimitsMultiply;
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
        stride: upright.width.within_limits_multiply(4),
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
  fn repeated_opaque_rows_respect_the_clip_and_padding() -> Result<(), RowLayoutError> {
    let source = CompositeSource {
      pixels: &[1, 2, 3, 0, 4, 5, 6, 0],
      size: Size {
        width: 1,
        height: 2,
      },
      transform: PictureTransform::NORMAL,
      crop: None,
      alpha: SourceAlpha::Opaque,
    };
    let mut bytes = [99; 54];
    let target = PixelTarget {
      bytes: &mut bytes,
      size: Size {
        width: 2,
        height: 6,
      },
      stride: 9,
    };
    let placement = Bounds {
      x0: 0,
      y0: 0,
      x1: 2,
      y1: 6,
    };
    let clip = Bounds {
      x0: 1,
      y0: 1,
      x1: 2,
      y1: 5,
    };
    composite_nearest(source, target, placement, clip)?;

    let first = [99, 99, 99, 99, 1, 2, 3, 255, 99];
    let last = [99, 99, 99, 99, 4, 5, 6, 255, 99];
    assert_eq!(
      bytes,
      [[99; 9], first, first, last, last, [99; 9]].as_flattened()
    );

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

  fn premultiplied_row() -> Result<Vec<u8>, Never> {
    Ok(
      (0u8..18)
        .flat_map(|column| match column {
          0..=7 => [column, 40, 80, u8::MAX],
          8..=15 => [0, 0, 0, 0],
          16 => [50, 20, 10, 128],
          _ => [120, 90, 60, u8::MAX],
        })
        .collect(),
    )
  }

  fn reference_row(pixels: &[u8], step: u32) -> Result<Vec<u8>, Never> {
    let Ok(stride) = index(step);
    let mut expected = Vec::new();

    for &source in pixels.as_chunks::<4>().0.iter().step_by(stride.max(1)) {
      let mut destination = [10, 20, 30, u8::MAX];
      let Ok(()) = over(&mut destination, source);
      expected.extend_from_slice(&destination);
    }

    Ok(expected)
  }

  #[test]
  fn blended_blocks_match_pixel_over_for_every_alpha_and_background_channel() {
    for alpha in 0..=u8::MAX {
      let mut source = [[0; 4]; 8];

      for (pixel, lane) in source.iter_mut().zip(0_u8..) {
        *pixel = [
          0,
          alpha.wrapping_div(2),
          u8::MAX,
          alpha.wrapping_add(lane.wrapping_mul(37)),
        ];
      }

      for back in 0..=u8::MAX {
        let mut actual = [[back, back, back, back]; 8];
        let mut expected = actual;

        for (pixel, sample) in expected.iter_mut().zip(source) {
          let Ok(()) = over(pixel, sample);
        }

        let Ok(()) = over_block(&mut actual, &source, None);
        assert_eq!(actual, expected, "alpha {alpha}, background {back}");

        let mut cleared = [[0x93; 4]; 8];
        let Ok(()) = over_block(&mut cleared, &source, Some([back; 4]));
        assert_eq!(cleared, expected, "alpha {alpha}, solid background {back}");
      }
    }
  }

  #[test]
  fn premultiplied_blocks_and_strided_downsampling_match_pixel_over() -> Result<(), RowLayoutError>
  {
    let Ok(source_pixels) = premultiplied_row();
    let source = CompositeSource {
      pixels: &source_pixels,
      size: Size {
        width: 18,
        height: 1,
      },
      transform: PictureTransform::NORMAL,
      crop: None,
      alpha: SourceAlpha::Premultiplied,
    };

    for (width, step) in [(18_u32, 1), (9, 2)] {
      let Ok(expected) = reference_row(&source_pixels, step);
      let Ok(length) = index(width);
      let placement = Bounds {
        x0: 0,
        y0: 0,
        x1: i64::from(width),
        y1: 1,
      };
      let clip = Bounds {
        x0: 0,
        y0: 0,
        x1: width,
        y1: 1,
      };

      for (alpha, initial) in [
        (SourceAlpha::Premultiplied, [10, 20, 30, u8::MAX]),
        (SourceAlpha::PremultipliedOn([10, 20, 30]), [0x93; 4]),
      ] {
        let mut bytes = initial.repeat(length.min(18));
        let target = PixelTarget {
          bytes: &mut bytes,
          size: Size { width, height: 1 },
          stride: width.wrapping_mul(4),
        };
        composite_nearest(CompositeSource { alpha, ..source }, target, placement, clip)?;
        assert_eq!(bytes, expected);
      }
    }

    Ok(())
  }
}
