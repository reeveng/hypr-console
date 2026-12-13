//! The AV1 eight-tap filter reads three samples before and four after each
//! filtered coordinate. A worker owns a 128 by 135 aligned scratch buffer
//! for the separated passes. Forward-strided vector loads use the hull of
//! eight rows. Negative strides collect row slices in interpolation order.

use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{index, indices};
use console_core_pixel_buffers::{RowLayout, RowLayoutError};
use console_core_single_instruction_multiple_data::Simd;
use console_core_video_interpolation::{
  FilterTaps, TapSpanOutsideSource, filter_8tap_u16_row, round_shift,
};
use core::cmp::Ordering;
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

const MAX_BLOCK: u64 = 128;
pub const SCRATCH_COLUMNS: NativeSize = 128;
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "the fixed row count is used as a Rust array length on every target"
  )
)]
pub const SCRATCH_ROWS: NativeSize = 135;

#[inline]
pub fn horizontal_windows<Sample>(
  input: &[Sample; 23],
) -> Result<[&[Sample; 16]; 8], RowLayoutError> {
  let mut windows = input.array_windows::<16>();
  let first = windows.next().ok_or(RowLayoutError::Bounds)?;
  let second = windows.next().ok_or(RowLayoutError::Bounds)?;
  let third = windows.next().ok_or(RowLayoutError::Bounds)?;
  let fourth = windows.next().ok_or(RowLayoutError::Bounds)?;
  let fifth = windows.next().ok_or(RowLayoutError::Bounds)?;
  let sixth = windows.next().ok_or(RowLayoutError::Bounds)?;
  let seventh = windows.next().ok_or(RowLayoutError::Bounds)?;
  let eighth = windows.next().ok_or(RowLayoutError::Bounds)?;
  Ok([first, second, third, fourth, fifth, sixth, seventh, eighth])
}

pub enum WordTapDirection {
  Horizontal,
  Vertical(u64),
}

#[inline]
#[doc = "Filters a high-bit-depth AV1 row along one axis. Horizontal-only interpolation includes the intermediate precision bias in AV1's rounding."]
pub fn filter_word_tap_row(
  simd: Simd,
  target: &mut [u16],
  input: &[u16],
  direction: WordTapDirection,
  taps: &[i8; 8],
  maximum: u16,
) -> Result<(), TapSpanOutsideSource> {
  let (step, bias) = match direction {
    WordTapDirection::Horizontal => {
      match ::core::cmp::PartialOrd::partial_cmp(&(maximum), &(2047)) {
        Some(::core::cmp::Ordering::Greater) => (1, 40),
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => (1, 34),
      }
    }
    WordTapDirection::Vertical(pitch) => (pitch, 32),
  };
  let coefficients = taps.map(i16::from);
  filter_8tap_u16_row::<6>(
    simd,
    input,
    &coefficients,
    FilterTaps {
      step,
      bias,
      maximum,
    },
    target,
  )
}

#[derive(Clone, Copy)]
pub struct EightTap {
  pub horizontal: Option<&'static [i8; 8]>,
  pub vertical: Option<&'static [i8; 8]>,
}

impl EightTap {
  pub fn filtered_axes(self) -> Result<Point<bool>, console_core_never::Never> {
    Ok(Point {
      x: self.horizontal.is_some(),
      y: self.vertical.is_some(),
    })
  }
}

#[derive(Clone, Copy)]
pub struct FilterFootprint {
  pub before: Point<u64>,
  pub size: Size<u64>,
}

pub fn read_extent(
  size: Size<u64>,
  filtered: Point<bool>,
) -> Result<FilterFootprint, RowLayoutError> {
  match (size.width, size.height) {
    (1..=MAX_BLOCK, 1..=MAX_BLOCK) => {}
    _invalid_size => return Err(RowLayoutError::Bounds),
  }

  let horizontal = u64::from(filtered.x);
  let vertical = u64::from(filtered.y);
  Ok(FilterFootprint {
    before: Point {
      x: horizontal.wrapping_mul(3),
      y: vertical.wrapping_mul(3),
    },
    size: Size {
      width: size.width.wrapping_add(horizontal.wrapping_mul(7)),
      height: size.height.wrapping_add(vertical.wrapping_mul(7)),
    },
  })
}

impl FilterFootprint {
  pub fn start(self, origin: u64, stride: i64) -> Result<u64, RowLayoutError> {
    let above = i64::try_from(self.before.y).map_err(|_| RowLayoutError::Bounds)?;
    let displacement = above
      .wrapping_neg()
      .checked_mul(stride)
      .ok_or(RowLayoutError::Bounds)?;
    origin
      .checked_add_signed(displacement)
      .and_then(|row| row.checked_sub(self.before.x))
      .ok_or(RowLayoutError::Bounds)
  }
}

pub struct PlaneRef<'a, Pixel> {
  data: &'a [Pixel],
  layout: RowLayout,
  stride: i64,
  first: u64,
}

impl<'a, Pixel> PlaneRef<'a, Pixel> {
  pub fn new(
    data: &'a [Pixel],
    size: Size<u64>,
    first: u64,
    stride: i64,
  ) -> Result<Self, RowLayoutError> {
    let layout = RowLayout::new(size, first, stride)?;
    layout.validate_len(data.len())?;

    Ok(Self {
      data,
      layout,
      stride,
      first,
    })
  }

  #[inline]
  pub fn row(&self, row: u64) -> Result<&'a [Pixel], RowLayoutError> {
    self.layout.row(self.data, row)
  }
}

pub struct PlaneMut<'a, Pixel> {
  data: &'a mut [Pixel],
  layout: RowLayout,
  size: Size<u64>,
}

impl<'a, Pixel> PlaneMut<'a, Pixel> {
  pub fn new(
    data: &'a mut [Pixel],
    size: Size<u64>,
    first: u64,
    stride: i64,
  ) -> Result<Self, RowLayoutError> {
    let layout = RowLayout::new(size, first, stride)?;
    layout.validate_len(data.len())?;

    Ok(Self { data, layout, size })
  }
}

pub struct Prediction<'a, Output> {
  source: PlaneRef<'a, u8>,
  output: PlaneMut<'a, Output>,
  filter: EightTap,
}

impl<'a, Output> Prediction<'a, Output> {
  pub fn new(
    output: PlaneMut<'a, Output>,
    input: &'a [u8],
    origin: u64,
    stride: i64,
    filter: EightTap,
  ) -> Result<Self, RowLayoutError> {
    let Ok(axes) = filter.filtered_axes();
    let footprint = read_extent(output.size, axes)?;
    let start = footprint.start(origin, stride)?;
    let source = PlaneRef::new(input, footprint.size, start, stride)?;

    Ok(Self {
      source,
      output,
      filter,
    })
  }
}

#[derive(FromBytes, IntoBytes, KnownLayout, Immutable)]
#[repr(C, align(64))]
pub struct MotionScratch([[i16; SCRATCH_COLUMNS]; SCRATCH_ROWS]);

pub struct VerticalInput<'a> {
  source: &'a PlaneRef<'a, u8>,
  row: u64,
  width: u64,
}

impl<'a> VerticalInput<'a> {
  pub fn rows(&self) -> Result<[&'a [u8]; 8], RowLayoutError> {
    let mut rows: [&[u8]; 8] = [&[]; 8];

    for (target, ordinal) in rows.iter_mut().zip(self.row..) {
      let row = self.source.row(ordinal)?;
      *target = row;
    }

    Ok(rows)
  }

  pub fn forward_span(&self) -> Result<Option<(&'a [u8], i64)>, RowLayoutError> {
    let stride = self.source.stride;

    match stride.cmp(&0) {
      Ordering::Less | Ordering::Equal => return Ok(None),
      Ordering::Greater => {}
    }

    let pitch = stride.cast_unsigned();
    let start = self.source.first.wrapping_add(self.row.wrapping_mul(pitch));
    let end = start
      .wrapping_add(pitch.wrapping_mul(7))
      .wrapping_add(self.width);
    let Ok(range) = indices(start..end);
    let data = self.source.data.get(range).ok_or(RowLayoutError::Bounds)?;
    Ok(Some((data, stride)))
  }
}

pub struct RowFilters<CopyRow, Horizontal, Intermediate, Vertical, Separable> {
  pub copy: CopyRow,
  pub horizontal: Horizontal,
  pub intermediate: Intermediate,
  pub vertical: Vertical,
  pub separable: Separable,
}

#[inline]
pub fn apply<Output>(
  prediction: Prediction<'_, Output>,
  scratch: &mut MotionScratch,
  filters: RowFilters<
    impl Fn(&mut [Output], &[u8]) -> Result<(), RowLayoutError>,
    impl Fn(&mut [Output], &[u8], &[i8; 8]) -> Result<(), RowLayoutError>,
    impl Fn(&mut [i16], &[u8], &[i8; 8]) -> Result<(), RowLayoutError>,
    impl Fn(
      &mut [Output],
      VerticalInput<'_>,
      &[i8; 8],
      &mut [[i16; SCRATCH_COLUMNS]; 8],
    ) -> Result<(), RowLayoutError>,
    impl Fn(&mut [Output], &[[i16; SCRATCH_COLUMNS]], &[i8; 8]) -> Result<(), RowLayoutError>,
  >,
) -> Result<(), RowLayoutError> {
  let Prediction {
    source,
    output,
    filter,
  } = prediction;
  let rows = output.layout.rows_mut(output.data)?;

  match (filter.horizontal, filter.vertical) {
    (None, None) => {
      let inputs = source.layout.rows(source.data)?;

      for (target, input) in rows.zip(inputs) {
        (filters.copy)(target, input)?;
      }
    }
    (Some(taps), None) => {
      let inputs = source.layout.rows(source.data)?;

      for (target, input) in rows.zip(inputs) {
        (filters.horizontal)(target, input, taps)?;
      }
    }
    (None, Some(taps)) => {
      let intermediate = scratch
        .0
        .first_chunk_mut::<8>()
        .ok_or(RowLayoutError::Bounds)?;

      for (row, target) in (0..).zip(rows) {
        (filters.vertical)(
          target,
          VerticalInput {
            source: &source,
            row,
            width: output.size.width,
          },
          taps,
          intermediate,
        )?;
      }
    }
    (Some(horizontal), Some(vertical)) => {
      let Ok(width) = index(output.size.width);
      let Ok(count) = index(output.size.height.wrapping_add(7));
      let intermediate = scratch.0.get_mut(..count).ok_or(RowLayoutError::Bounds)?;

      let inputs = source.layout.rows(source.data)?;

      for (target, input) in intermediate.iter_mut().zip(inputs) {
        let samples = target.get_mut(..width).ok_or(RowLayoutError::Bounds)?;
        (filters.intermediate)(samples, input, horizontal)?;
      }

      for (row, target) in rows.enumerate() {
        let tail = intermediate.get(row..).ok_or(RowLayoutError::Bounds)?;
        (filters.separable)(target, tail, vertical)?;
      }
    }
  }

  Ok(())
}

pub type Put8 = for<'a> fn(Prediction<'a, u8>, &mut MotionScratch) -> Result<(), RowLayoutError>;
pub type Prep8 =
  for<'a> fn(Prediction<'a, i16>, &mut MotionScratch) -> Result<(), RowLayoutError>;

#[derive(Clone, Copy)]
pub struct MotionCompensation {
  pub put: Put8,
  pub prep: Prep8,
}

impl Default for MotionCompensation {
  fn default() -> Self {
    Self {
      put: scalar_put,
      prep: scalar_prep,
    }
  }
}

fn horizontal_sum(source: &[u8], weights: &[i8; 8]) -> Result<i32, Never> {
  Ok(
    source
      .iter()
      .zip(weights)
      .fold(0_i32, |sum, (&pixel, &weight)| {
        sum.wrapping_add(i32::from(pixel).wrapping_mul(i32::from(weight)))
      }),
  )
}

fn horizontal(output: &mut [i16], input: &[u8], taps: &[i8; 8]) -> Result<(), RowLayoutError> {
  for (target, window) in output.iter_mut().zip(input.windows(8)) {
    let Ok(added) = horizontal_sum(window, taps);
    let sum = round_shift(added, 2);
    let Ok(pixel) = console_core_number_conversion::wrapped(sum);
    *target = pixel;
  }

  Ok(())
}

fn vertical<Sample: Copy, Output>(
  output: &mut [Output],
  rows: [&[Sample]; 8],
  taps: &[i8; 8],
  mut finish: impl FnMut(&mut Output, i32),
) -> Result<(), RowLayoutError>
where
  i32: From<Sample>,
{
  for (column, target) in output.iter_mut().enumerate() {
    let mut sum = 0_i32;

    for (row, &tap) in rows.iter().zip(taps) {
      let &sample = row.get(column).ok_or(RowLayoutError::Bounds)?;
      sum = sum.wrapping_add(i32::from(sample).wrapping_mul(<i32 as From<i8>>::from(tap)));
    }

    finish(target, sum);
  }

  Ok(())
}

fn byte(sum: i32) -> Result<u8, Never> {
  console_core_number_conversion::wrapped(sum.clamp(0, 255))
}

pub fn copy_pixels(target: &mut [u8], source: &[u8]) -> Result<(), RowLayoutError> {
  for (pixel, &sample) in target.iter_mut().zip(source) {
    *pixel = sample;
  }

  Ok(())
}

pub fn copy_predictors(target: &mut [i16], source: &[u8]) -> Result<(), RowLayoutError> {
  for (pixel, &sample) in target.iter_mut().zip(source) {
    *pixel = i16::from(sample).wrapping_shl(4);
  }

  Ok(())
}

pub fn scalar_vertical_put(
  target: &mut [u8],
  source: VerticalInput<'_>,
  taps: &[i8; 8],
) -> Result<(), RowLayoutError> {
  let rows = source.rows()?;
  vertical(target, rows, taps, |pixel, sum| {
    let Ok(color) = byte(round_shift(sum, 6));
    *pixel = color;
  })
}

fn scalar_put(
  prediction: Prediction<'_, u8>,
  scratch: &mut MotionScratch,
) -> Result<(), RowLayoutError> {
  apply(
    prediction,
    scratch,
    RowFilters {
      copy: copy_pixels,
      horizontal: |target: &mut [u8], source: &[u8], taps: &[i8; 8]| {
        for (pixel, window) in target.iter_mut().zip(source.windows(8)) {
          let Ok(sum) = horizontal_sum(window, taps);
          let Ok(color) = byte(sum.wrapping_add(34).wrapping_shr(6));
          *pixel = color;
        }

        Ok(())
      },
      intermediate: horizontal,
      vertical: |target: &mut [u8],
                 source: VerticalInput<'_>,
                 taps: &[i8; 8],
                 _: &mut [[i16; SCRATCH_COLUMNS]; 8]| {
        scalar_vertical_put(target, source, taps)
      },
      separable: |target: &mut [u8], source: &[[i16; SCRATCH_COLUMNS]], taps: &[i8; 8]| {
        let rows = source.first_chunk::<8>().ok_or(RowLayoutError::Bounds)?;
        vertical(
          target,
          rows.each_ref().map(<[_; SCRATCH_COLUMNS]>::as_slice),
          taps,
          |pixel, sum| {
            let Ok(color) = byte(round_shift(sum, 10));
            *pixel = color;
          },
        )
      },
    },
  )
}

fn scalar_prep(
  prediction: Prediction<'_, i16>,
  scratch: &mut MotionScratch,
) -> Result<(), RowLayoutError> {
  let finish = |pixel: &mut i16, sum, shift| {
    let Ok(value) = console_core_number_conversion::wrapped(round_shift(sum, shift));
    *pixel = value;
  };
  apply(
    prediction,
    scratch,
    RowFilters {
      copy: copy_predictors,
      horizontal,
      intermediate: horizontal,
      vertical: |target: &mut [i16],
                 source: VerticalInput<'_>,
                 taps: &[i8; 8],
                 _: &mut [[i16; SCRATCH_COLUMNS]; 8]| {
        let rows = source.rows()?;
        vertical(target, rows, taps, |pixel, sum| finish(pixel, sum, 2))
      },
      separable: |target: &mut [i16], source: &[[i16; SCRATCH_COLUMNS]], taps: &[i8; 8]| {
        let rows = source.first_chunk::<8>().ok_or(RowLayoutError::Bounds)?;
        vertical(
          target,
          rows.each_ref().map(<[_; SCRATCH_COLUMNS]>::as_slice),
          taps,
          |pixel, sum| finish(pixel, sum, 6),
        )
      },
    },
  )
}
