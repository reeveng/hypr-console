//! Checked strided rows and owned, row-major color pixels. Each owned pixel contains four eight-bit channels
//! in red, green, blue, alpha order. With straight alpha, the color channels
//! store their original intensities independently of opacity.
//! [`Rgba8`] stores those channels in byte order. [`rgba_pixels`] borrows the
//! complete pixels in a packed RGBA byte slice, and [`rgba_pixels_mut`]
//! borrows them mutably.
//! [`copy_rotated_region`] reorders complete pixels without interpreting their channels.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
extern crate alloc;
#[cfg(test)]
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

pub mod prediction;
mod rotation;
mod rows;
pub use rotation::{PixelTarget, copy_rotated_region};
pub use rows::{RowLayout, RowLayoutError, copy_clamped_window};

pub const BYTES_PER_PIXEL: u32 = 4;

pub type Rgba8 = [u8; 4];

#[derive(Clone, Copy)]
pub struct LinearLayout {
  pub size: Size<u32>,
  pub stride: u32,
  pub offset: u32,
}

impl LinearLayout {
  #[doc = "Validate the first pixel and every row of a four-byte-per-pixel transfer."]
  pub fn rows(self) -> Result<RowLayout, RowLayoutError> {
    let Self {
      size,
      stride,
      offset,
    } = self;

    match (
      stride.wrapping_rem(BYTES_PER_PIXEL),
      offset.wrapping_rem(BYTES_PER_PIXEL),
    ) {
      (0, 0) => {}
      _ => return Err(RowLayoutError::Stride),
    }

    let bytes = Size {
      width: u64::from(size.width).within_limits_multiply(u64::from(BYTES_PER_PIXEL)),
      height: u64::from(size.height),
    };
    RowLayout::new(bytes, u64::from(offset), i64::from(stride))
  }

  pub fn transfer(self, source: &[u8], destination: &mut [u8]) -> Result<(), RowLayoutError> {
    let layout = self.rows()?;
    let rows = layout.rows(source)?;
    let packed = layout.packed()?;
    let output = packed.rows_mut(destination)?;

    for (out, input) in output.zip(rows) {
      out
        .iter_mut()
        .zip(input)
        .for_each(|(byte, value)| *byte = *value);
    }

    Ok(())
  }
}

pub fn rgba_pixels(bytes: &[u8]) -> Result<&[Rgba8], Never> {
  Ok(bytes.as_chunks().0)
}

pub fn rgba_pixels_mut(bytes: &mut [u8]) -> Result<&mut [Rgba8], Never> {
  Ok(bytes.as_chunks_mut().0)
}

#[doc = "Replace RGB with rounded BT.601 luma and preserve alpha."]
pub fn grayscale_rgba(pixels: &mut [Rgba8]) -> Result<(), Never> {
  for [red, green, blue, _alpha] in pixels {
    let luma = u32::from(*red)
      .wrapping_mul(299)
      .wrapping_add(u32::from(*green).wrapping_mul(587))
      .wrapping_add(u32::from(*blue).wrapping_mul(114))
      .wrapping_add(500)
      .wrapping_div(1000);
    let Ok(gray) = fitted(luma);
    *red = gray;
    *green = gray;
    *blue = gray;
  }

  Ok(())
}

#[cfg(kani)]
#[path = "../proofs/grayscale.rs"]
mod grayscale_laws;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedPixels {
  pub size: Size<u32>,
  pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packing {
  Complete,
  Mismatched,
}

impl Packing {
  pub fn rgba(size: Size<u32>, bytes: &[u8]) -> Result<Self, Never> {
    let Ok(available) = fitted::<_, u64>(bytes.len());
    let area =
      ::core::primitive::u64::wrapping_mul(u64::from(size.width), u64::from(size.height));
    let required = area
      .checked_mul(u64::from(BYTES_PER_PIXEL))
      .reject(|required| *required != available);

    Ok(match (area, required) {
      (0, _) | (_, None) => Self::Mismatched,
      (_, Some(_)) => Self::Complete,
    })
  }
}

impl PackedPixels {
  pub fn packing(&self) -> Result<Packing, Never> {
    Packing::rgba(self.size, &self.bytes)
  }

  pub fn pixels(&self) -> Result<&[Rgba8], Never> {
    rgba_pixels(&self.bytes)
  }

  pub fn pixel_at(&self, point: Point<u32>) -> Result<Option<Rgba8>, Never> {
    match (
      point.x.cmp(&self.size.width),
      point.y.cmp(&self.size.height),
    ) {
      (Ordering::Less, Ordering::Less) => {}
      (Ordering::Equal | Ordering::Greater, _)
      | (Ordering::Less, Ordering::Equal | Ordering::Greater) => return Ok(None),
    }

    let offset = ::core::primitive::u64::wrapping_add(
      ::core::primitive::u64::wrapping_mul(u64::from(point.y), u64::from(self.size.width)),
      u64::from(point.x),
    );
    let Ok(offset_2) = index(offset);
    let Ok(pixels) = self.pixels();

    Ok(pixels.get(offset_2).copied())
  }

  pub fn into_strided(self) -> Result<StridedPixels, Never> {
    StridedPixels::packed(self.size, self.bytes)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StridedPixels {
  pub width: u32,
  pub height: u32,
  pub stride: u32,
  pub bytes: Vec<u8>,
}

impl StridedPixels {
  pub fn packed(size: Size<u32>, bytes: Vec<u8>) -> Result<Self, Never> {
    let stride = size.width.within_limits_multiply(BYTES_PER_PIXEL);

    Ok(Self {
      width: size.width,
      height: size.height,
      stride,
      bytes,
    })
  }

  pub fn size(&self) -> Result<Size<u32>, Never> {
    Ok(Size {
      width: self.width,
      height: self.height,
    })
  }

  pub fn required_bytes(size: Size<u32>, stride: u32) -> Result<Option<u64>, Never> {
    let width = u64::from(size.width).wrapping_mul(u64::from(BYTES_PER_PIXEL));
    let height = u64::from(size.height);
    rows::row_extent(Size { width, height }, u64::from(stride))
  }

  pub fn rows(&self) -> Result<Option<impl Iterator<Item = &[Rgba8]>>, Never> {
    let width = u64::from(self.width).wrapping_mul(u64::from(BYTES_PER_PIXEL));
    let size = Size {
      width,
      height: u64::from(self.height),
    };
    let rows =
      RowLayout::new(size, 0, i64::from(self.stride)).and_then(|layout| layout.rows(&self.bytes));

    Ok(match rows {
      Ok(visible) => Some(visible.map(|row| {
        let Ok(pixels) = rgba_pixels(row);
        pixels
      })),
      Err(_invalid_or_incomplete_layout) => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn linear_transfers_validate_both_buffers_before_writing() {
    let source = b"skipabcd----efgh";
    let layout = LinearLayout {
      size: Size {
        width: 1,
        height: 2,
      },
      stride: 8,
      offset: 4,
    };
    let mut output = [0; 9];

    for (invalid, fault) in [
      (
        LinearLayout {
          stride: 0,
          ..layout
        },
        RowLayoutError::Stride,
      ),
      (
        LinearLayout {
          stride: 5,
          ..layout
        },
        RowLayoutError::Stride,
      ),
      (
        LinearLayout {
          offset: 2,
          ..layout
        },
        RowLayoutError::Stride,
      ),
      (
        LinearLayout {
          offset: 8,
          ..layout
        },
        RowLayoutError::Bounds,
      ),
      (
        LinearLayout {
          size: Size {
            width: 1,
            height: 0,
          },
          ..layout
        },
        RowLayoutError::Empty,
      ),
    ] {
      assert_eq!(invalid.transfer(source, &mut output), Err(fault));
      assert_eq!(output, [0; 9]);
    }

    let mut short = [0; 7];
    assert_eq!(
      layout.transfer(source, &mut short),
      Err(RowLayoutError::Bounds)
    );
    assert_eq!(short, [0; 7]);
    assert_eq!(layout.transfer(source, &mut output), Ok(()));
    assert_eq!(&output, b"abcdefgh\0");
  }

  #[test]
  fn borrowing_rows_skips_padding_even_when_the_final_row_has_none() {
    let mut buffer = StridedPixels {
      width: 1,
      height: 2,
      stride: 6,
      bytes: vec![1, 2, 3, 4, 99, 99, 5, 6, 7, 8],
    };
    let Ok(rows) = buffer.rows();
    let visible = rows.map(|row_views| row_views.collect::<Vec<_>>());

    assert_eq!(
      visible,
      Some(vec![[[1, 2, 3, 4]].as_slice(), [[5, 6, 7, 8]].as_slice()])
    );

    buffer.bytes.truncate(9);
    assert!(matches!(buffer.rows(), Ok(None)));

    buffer.stride = 3;
    assert!(matches!(buffer.rows(), Ok(None)));
  }

  #[test]
  fn a_packed_buffer_checks_pixel_coordinates_and_transfers_its_allocation() {
    let buffer = PackedPixels {
      size: Size {
        width: 1,
        height: 2,
      },
      bytes: vec![1, 2, 3, 4, 5, 6, 7, 8],
    };
    let address = buffer.bytes.as_ptr();

    assert_eq!(buffer.packing(), Ok(Packing::Complete));
    assert_eq!(
      buffer.pixel_at(Point { x: 0, y: 1 }),
      Ok(Some([5, 6, 7, 8]))
    );
    assert_eq!(buffer.pixel_at(Point { x: 1, y: 0 }), Ok(None));

    let Ok(strided) = buffer.into_strided();
    assert_eq!(strided.stride, 4);
    assert_eq!(strided.bytes.as_ptr(), address);
  }
}
