//! Copy a rectangle of packed four-byte pixels through an orthogonal rotation.

use super::{BYTES_PER_PIXEL, RowLayout, RowLayoutError};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index, indices};
use console_core_screen_orientation::Transform;
use core::cmp::Ordering;

pub struct PixelTarget<'pixels> {
  pub bytes: &'pixels mut [u8],
  pub size: Size<u32>,
  pub stride: u32,
}

#[doc = "Copy a rectangle from a tightly packed upright picture to a strided target."]
#[doc = "Both layouts are checked before writing. Pixels are copied byte for byte."]
pub fn copy_rotated_region(
  transform: Transform,
  picture: &[u8],
  target: PixelTarget<'_>,
  area: Rectangle<u32>,
) -> Result<(), RowLayoutError> {
  let Ok(size) = transform.picture_size(target.size);
  copy_bottom(area, size)?;

  match (area.size.width, area.size.height) {
    (0, _) | (_, 0) => return Ok(()),
    (1.., 1..) => {}
  }

  let stride = u64::from(size.width).within_limits_multiply(u64::from(BYTES_PER_PIXEL));
  let step = i64::from(size.width).within_limits_multiply(i64::from(BYTES_PER_PIXEL));
  let source_layout = RowLayout::new(
    Size {
      width: stride,
      height: u64::from(size.height),
    },
    0,
    step,
  )?;
  copy_validate_len(picture, &target, &source_layout)?;

  let source = PictureRows {
    pixels: picture.as_chunks::<4>().0,
    stride: size.width,
    area,
  };
  let Ok(destination) = transform.rectangle_on_panel(target.size, area);

  copy_destination(transform, target, source, destination)
}

fn copy_bottom(area: Rectangle<u32>, size: Size<u32>) -> Result<(), RowLayoutError> {
  let right = area
    .origin
    .x
    .checked_add(area.size.width)
    .ok_or(RowLayoutError::Bounds)?;
  let bottom = area
    .origin
    .y
    .checked_add(area.size.height)
    .ok_or(RowLayoutError::Bounds)?;

  match (right.cmp(&size.width), bottom.cmp(&size.height)) {
    (Ordering::Greater, _) | (_, Ordering::Greater) => return Err(RowLayoutError::Bounds),
    (Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => {}
  }

  Ok(())
}

fn copy_validate_len(
  picture: &[u8],
  target: &PixelTarget<'_>,
  source_layout: &RowLayout,
) -> Result<(), RowLayoutError> {
  source_layout.validate_len(picture.len())?;
  let target_layout = region_layout(
    Rectangle {
      origin: Point::default(),
      size: target.size,
    },
    target.stride,
  )?;
  target_layout.validate_len(target.bytes.len())?;
  Ok(())
}

fn copy_destination(
  transform: Transform,
  target: PixelTarget<'_>,
  source: PictureRows<'_>,
  destination: Rectangle<u32>,
) -> Result<(), RowLayoutError> {
  match transform {
    Transform::Normal => copy_rows(target, source, destination, RowOrder::Forward),
    Transform::Degrees180 => copy_rows(target, source, destination, RowOrder::Reversed),
    Transform::Degrees90 => transpose(target, source, destination, QuarterTurn::Clockwise),
    Transform::Degrees270 => {
      transpose(target, source, destination, QuarterTurn::Counterclockwise)
    }
  }
}

fn region_layout(area: Rectangle<u32>, stride: u32) -> Result<RowLayout, RowLayoutError> {
  let bytes = u64::from(BYTES_PER_PIXEL);
  let offset = u64::from(area.origin.y)
    .within_limits_multiply(u64::from(stride))
    .within_limits_add(u64::from(area.origin.x).within_limits_multiply(bytes));

  RowLayout::new(
    Size {
      width: u64::from(area.size.width).within_limits_multiply(bytes),
      height: u64::from(area.size.height),
    },
    offset,
    i64::from(stride),
  )
}

struct PictureRows<'picture> {
  pixels: &'picture [[u8; 4]],
  stride: u32,
  area: Rectangle<u32>,
}

impl PictureRows<'_> {
  fn rows(&self) -> Result<impl DoubleEndedIterator<Item = &[[u8; 4]]> + Clone, Never> {
    let Ok(stride) = index(self.stride);
    let Ok(top) = index(self.area.origin.y);
    let Ok(height) = index(self.area.size.height);
    let Ok(left) = index(self.area.origin.x);
    let Ok(right) = index(self.area.origin.x.within_limits_add(self.area.size.width));

    Ok(
      self
        .pixels
        .chunks_exact(stride.max(1))
        .skip(top)
        .take(height)
        .flat_map(move |row| row.get(left..right)),
    )
  }
}

enum RowOrder {
  Forward,
  Reversed,
}

#[cfg_attr(
  dylint_lib = "explicit056_no_hidden_panic_api",
  expect(
    explicit056_no_hidden_panic_api,
    reason = "the validated source and destination rectangles have the same row width in either half-turn orientation"
  )
)]
fn copy_rows(
  target: PixelTarget<'_>,
  source: PictureRows<'_>,
  area: Rectangle<u32>,
  order: RowOrder,
) -> Result<(), RowLayoutError> {
  let Ok(mut source_rows) = source.rows();
  let layout = region_layout(area, target.stride)?;
  let rows = layout.rows_mut(target.bytes)?;

  for row in rows {
    let (destination, _) = row.as_chunks_mut::<4>();

    match order {
      RowOrder::Forward => {
        let line = source_rows.next().ok_or(RowLayoutError::Bounds)?;
        destination.copy_from_slice(line);
      }
      RowOrder::Reversed => {
        let line = source_rows.next_back().ok_or(RowLayoutError::Bounds)?;

        for (pixel, sample) in destination.iter_mut().zip(line.iter().rev()) {
          *pixel = *sample;
        }
      }
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::vec;
  use alloc::vec::Vec;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
  use console_core_geometry::Containment;

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "the test buffer size comes from a fixed panel and two fixed row strides"
    )
  )]
  fn an_offset_region_matches_point_projection_with_odd_or_aligned_stride()
  -> Result<(), RowLayoutError> {
    let panel: Size<u32> = Size {
      width: 9,
      height: 2568,
    };

    for (transform, stride) in
      console_core_screen_orientation::EVERY
        .into_iter()
        .flat_map(|transform| {
          [37_u32, 40]
            .into_iter()
            .map(move |stride| (transform, stride))
        })
    {
      let Ok(size) = transform.picture_size(panel);
      let area = Rectangle {
        origin: Point { x: 1, y: 2 },
        size: Size {
          width: size.width.within_limits_subtract(1),
          height: size.height.within_limits_subtract(2),
        },
      };
      let picture: Vec<u8> = (0..size.width.within_limits_multiply(size.height))
        .flat_map(u32::to_le_bytes)
        .collect();
      let bytes = stride
        .within_limits_multiply(panel.height.within_limits_subtract(1))
        .within_limits_add(panel.width.within_limits_multiply(BYTES_PER_PIXEL));
      let Ok(length) = index(bytes);
      let mut pixels = vec![0x5a; length];
      let mut expected = pixels.clone();

      for (y, x) in (0..panel.height).flat_map(|y| (0..panel.width).map(move |x| (y, x))) {
        let Ok(at) = transform.pixel_on_picture(panel, Point { x, y });
        let Ok(containment) = area.contains(at);

        match containment {
          Containment::Inside => {
            let start = y
              .within_limits_multiply(stride)
              .within_limits_add(x.within_limits_multiply(BYTES_PER_PIXEL));
            let Ok(first) = index(start);
            let sample = at
              .y
              .within_limits_multiply(size.width)
              .within_limits_add(at.x)
              .to_le_bytes();
            let pixel = expected
              .get_mut(first..)
              .and_then(|tail| tail.first_chunk_mut::<4>())
              .ok_or(RowLayoutError::Bounds)?;
            *pixel = sample;
          }
          Containment::Outside => {}
        }
      }

      copy_rotated_region(
        transform,
        &picture,
        PixelTarget {
          bytes: &mut pixels,
          size: panel,
          stride,
        },
        area,
      )?;
      assert_eq!(pixels, expected, "{transform:?}, stride {stride}");
    }

    Ok(())
  }

  #[test]
  fn malformed_layouts_leave_the_target_untouched() {
    let size = Size {
      width: 2,
      height: 2,
    };
    let area = Rectangle {
      origin: Point::default(),
      size,
    };
    let mut output = [0x5a; 15];

    let result = copy_rotated_region(
      Transform::Degrees90,
      &[1; 16],
      PixelTarget {
        bytes: &mut output,
        size,
        stride: 8,
      },
      area,
    );

    assert_eq!(result, Err(RowLayoutError::Bounds));
    assert_eq!(output, [0x5a; 15]);
  }
}

#[derive(Clone, Copy)]
enum QuarterTurn {
  Clockwise,
  Counterclockwise,
}

fn transpose(
  target: PixelTarget<'_>,
  source: PictureRows<'_>,
  area: Rectangle<u32>,
  turn: QuarterTurn,
) -> Result<(), RowLayoutError> {
  let stride = target.stride;
  let top = u64::from(area.origin.y).within_limits_multiply(u64::from(stride));
  let length = u64::from(area.size.height).within_limits_multiply(u64::from(stride));
  let Ok(start) = index(top);
  let Ok(available) = fixed_index(target.bytes.len());
  let Ok(limit) = index(top.within_limits_add(length).min(available));
  let output = target
    .bytes
    .get_mut(start..limit)
    .ok_or(RowLayoutError::Bounds)?;

  match stride.wrapping_rem(BYTES_PER_PIXEL) {
    0 => {
      let (pixels, _) = output.as_chunks_mut::<4>();
      let grid = TransposeGrid {
        stride: stride.wrapping_div(BYTES_PER_PIXEL),
        left: area.origin.x,
      };
      transpose_rows(pixels, grid, source, turn, |row| row)
    }
    _ => {
      let grid = TransposeGrid {
        stride,
        left: area.origin.x,
      };
      transpose_rows(output, grid, source, turn, |row| row.as_chunks_mut::<4>().0)
    }
  }
}

struct TransposeGrid {
  stride: u32,
  left: u32,
}

#[doc = "Write neighboring columns across a small group of destination rows while their cache lines are warm."]
fn transpose_rows<Element>(
  destination: &mut [Element],
  grid: TransposeGrid,
  source: PictureRows<'_>,
  turn: QuarterTurn,
  pixels: impl Fn(&mut [Element]) -> &mut [[u8; 4]] + Copy,
) -> Result<(), RowLayoutError> {
  #[doc = "Two strips span the handheld panel’s 2560 rows."]
  const ROWS_PER_STRIP: u64 = 1280;
  let Ok(pitch) = index(grid.stride);
  let Ok(strip_length) = index(u64::from(grid.stride).within_limits_multiply(ROWS_PER_STRIP));
  let source_width = u64::from(source.area.size.width);
  let source_height = u64::from(source.area.size.height);
  let left = u64::from(grid.left);
  let Ok(source_rows) = source.rows();
  let strips = destination.chunks_mut(strip_length.max(1));

  for (strip_number, strip_rows) in strips.enumerate() {
    let Ok(strip) = fixed_index(strip_number);
    let first = strip.within_limits_multiply(ROWS_PER_STRIP);
    let Ok(row_count) = fixed_index(strip_rows.len().div_ceil(pitch.max(1)));
    let after = first.within_limits_add(row_count);
    let Ok(span) = indices(match turn {
      QuarterTurn::Clockwise => {
        source_width.within_limits_subtract(after)..source_width.within_limits_subtract(first)
      }
      QuarterTurn::Counterclockwise => first..after,
    });

    let mut rows = source_rows.clone().map(|row| row.get(span.clone()));
    let groups = source_height.wrapping_div(4);

    for group in 0..groups {
      let a = rows.next().flatten().ok_or(RowLayoutError::Bounds)?;
      let b = rows.next().flatten().ok_or(RowLayoutError::Bounds)?;
      let c = rows.next().flatten().ok_or(RowLayoutError::Bounds)?;
      let d = rows.next().flatten().ok_or(RowLayoutError::Bounds)?;
      let first_column = group.within_limits_multiply(4);
      let columns = strip_rows.chunks_mut(pitch.max(1)).map(pixels);

      match turn {
        QuarterTurn::Clockwise => {
          copy_four_columns(
            columns.rev(),
            left.within_limits_add(first_column),
            [a, b, c, d],
          )?;
        }
        QuarterTurn::Counterclockwise => {
          let offset = source_height
            .within_limits_subtract(4)
            .within_limits_subtract(first_column);
          copy_four_columns(columns, left.within_limits_add(offset), [d, c, b, a])?;
        }
      }
    }

    for (source_row, row) in (groups.within_limits_multiply(4)..).zip(rows) {
      let samples = row.ok_or(RowLayoutError::Bounds)?;
      let columns = strip_rows.chunks_mut(pitch.max(1)).map(pixels);

      match turn {
        QuarterTurn::Clockwise => {
          copy_column(columns.rev(), left.within_limits_add(source_row), samples)?;
        }
        QuarterTurn::Counterclockwise => {
          let column = left.within_limits_add(
            source_height
              .within_limits_subtract(1)
              .within_limits_subtract(source_row),
          );
          copy_column(columns, column, samples)?;
        }
      }
    }
  }

  Ok(())
}

fn copy_four_columns<'rows>(
  mut rows: impl Iterator<Item = &'rows mut [[u8; 4]]>,
  column: u64,
  [a, b, c, d]: [&[[u8; 4]]; 4],
) -> Result<(), RowLayoutError> {
  let (blocks_a, tail_a) = a.as_chunks::<4>();
  let (blocks_b, tail_b) = b.as_chunks::<4>();
  let (blocks_c, tail_c) = c.as_chunks::<4>();
  let (blocks_d, tail_d) = d.as_chunks::<4>();
  let blocks = blocks_a
    .iter()
    .zip(blocks_b)
    .zip(blocks_c.iter().zip(blocks_d));

  for (([a0, a1, a2, a3], [b0, b1, b2, b3]), ([c0, c1, c2, c3], [d0, d1, d2, d3])) in blocks {
    write_four(rows.next(), column, [*a0, *b0, *c0, *d0])?;
    write_four(rows.next(), column, [*a1, *b1, *c1, *d1])?;
    write_four(rows.next(), column, [*a2, *b2, *c2, *d2])?;
    write_four(rows.next(), column, [*a3, *b3, *c3, *d3])?;
  }

  for ((first, second), (third, fourth)) in
    tail_a.iter().zip(tail_b).zip(tail_c.iter().zip(tail_d))
  {
    write_four(rows.next(), column, [*first, *second, *third, *fourth])?;
  }

  Ok(())
}

#[inline]
fn write_four(
  row: Option<&mut [[u8; 4]]>,
  column: u64,
  samples: [[u8; 4]; 4],
) -> Result<(), RowLayoutError> {
  let Ok(offset) = index(column);
  let target = row
    .and_then(|line| line.get_mut(offset..))
    .and_then(|rest| rest.first_chunk_mut::<4>())
    .ok_or(RowLayoutError::Bounds)?;
  *target = samples;

  Ok(())
}

fn copy_column<'rows>(
  rows: impl Iterator<Item = &'rows mut [[u8; 4]]>,
  column: u64,
  samples: &[[u8; 4]],
) -> Result<(), RowLayoutError> {
  let Ok(offset) = index(column);

  for (row, sample) in rows.zip(samples) {
    let target = row.get_mut(offset).ok_or(RowLayoutError::Bounds)?;
    *target = *sample;
  }

  Ok(())
}
