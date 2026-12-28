use super::{Rav1dMCDSPContext, UnscaledBlock, UnscaledSampling};
use crate::src::cpu::{CpuFlags, flags_for_mask};
use crate::src::enum_map::EnumKey;
use crate::src::error::{Rav1dError::EINVAL, Rav1dResult};
use crate::src::levels::Filter2d;
use console_core_aomedia_video_1_digital_signal_processing::{
  EightTap, MotionCompensation, MotionScratch, PlaneMut, Prediction, read_extent,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_pixel_buffers::{RowLayout, RowLayoutError};
use zerocopy::FromZeros;

const FILTERS: [Filter2d; 9] = [
  Filter2d::Regular8Tap,
  Filter2d::RegularSmooth8Tap,
  Filter2d::RegularSharp8Tap,
  Filter2d::SmoothRegular8Tap,
  Filter2d::Smooth8Tap,
  Filter2d::SmoothSharp8Tap,
  Filter2d::SharpRegular8Tap,
  Filter2d::SharpSmooth8Tap,
  Filter2d::Sharp8Tap,
];

struct Fixture {
  input: [Vec<u8>; 2],
  origin: u64,
  pitch: i64,
  extent: Size<u64>,
  filter: EightTap,
  output_origin: u64,
  output_pitch: i64,
  output_length: u64,
}

#[derive(Clone, Copy)]
enum RowOrder {
  Forward,
  Reverse,
}

const PIXEL_PADDING: u8 = 123;
const PREDICTOR_PADDING: i16 = -30_000;

#[cfg_attr(
  dylint_lib = "explicit088_no_arriving_length",
  expect(
    explicit088_no_arriving_length,
    reason = "fixture lengths are derived from validated AV1 blocks or the fixed test sizes, with at most 128 samples across and seven extra input rows"
  )
)]
fn seeded<T: Clone>(sample: T, length: u64) -> Result<Vec<T>, Never> {
  let Ok(count) = index(length);

  Ok(vec![sample; count])
}

impl Fixture {
  fn new(sampling: UnscaledSampling, mode: Filter2d, order: RowOrder) -> Rav1dResult<Self> {
    let block = UnscaledBlock::new(mode, sampling)?;
    let Ok(filter) = block.resolved_eight_tap();
    let size = Size {
      width: u64::from(sampling.size.width.cast_unsigned()),
      height: u64::from(sampling.size.height.cast_unsigned()),
    };
    Self::from_size(order, filter, size)
  }

  fn from_size(order: RowOrder, filter: EightTap, size: Size<u64>) -> Rav1dResult<Self> {
    let Ok(axes) = filter.filtered_axes();
    let footprint = read_extent(size, axes).map_err(|_| EINVAL)?;
    let stride = (footprint.size.width | 1).wrapping_add(4);
    let output_stride = (size.width | 1).wrapping_add(6);
    let (pitch, output_pitch, first, output_origin) = match order {
      RowOrder::Forward => (stride.cast_signed(), output_stride.cast_signed(), 5, 3),
      RowOrder::Reverse => (
        stride.cast_signed().wrapping_neg(),
        output_stride.cast_signed().wrapping_neg(),
        footprint
          .size
          .height
          .within_limits_subtract(1)
          .within_limits_multiply(stride)
          .within_limits_add(5),
        size
          .height
          .within_limits_subtract(1)
          .within_limits_multiply(output_stride)
          .within_limits_add(3),
      ),
    };
    let origin = first
      .wrapping_add_signed(footprint.before.y.cast_signed().wrapping_mul(pitch))
      .wrapping_add(footprint.before.x);
    let input_length = footprint
      .size
      .height
      .within_limits_multiply(stride)
      .within_limits_add(10);
    let output_length = size
      .height
      .within_limits_multiply(output_stride)
      .within_limits_add(12);
    let Ok(first_buffer) = seeded(0x42, input_length);
    let Ok(second_buffer) = seeded(0xa9, input_length);
    let mut input = [first_buffer, second_buffer];
    let [first_input, second_input] = &mut input;
    let input_layout = RowLayout::new(footprint.size, first, pitch).map_err(|_| EINVAL)?;
    Self::from_rows_mut(first_input, second_input, &input_layout)?;

    Ok(Self {
      input,
      origin,
      pitch,
      extent: size,
      filter,
      output_origin,
      output_pitch,
      output_length,
    })
  }

  fn from_rows_mut(
    first_input: &mut Vec<u8>,
    second_input: &mut Vec<u8>,
    input_layout: &RowLayout,
  ) -> Rav1dResult<()> {
    let first_rows = input_layout.rows_mut(first_input).map_err(|_| EINVAL)?;
    let second_rows = input_layout.rows_mut(second_input).map_err(|_| EINVAL)?;
    let mut seed = 0xea06_c541_u32;

    for (first_row, second_row) in first_rows.zip(second_rows) {
      for (a, b) in first_row.iter_mut().zip(second_row) {
        seed ^= seed.wrapping_shl(13);
        seed ^= seed.wrapping_shr(17);
        seed ^= seed.wrapping_shl(5);
        let [sample, ..] = seed.to_le_bytes();
        *a = sample;
        *b = sample;
      }
    }

    Ok(())
  }

  fn render(
    &self,
    table: MotionCompensation,
    input: &[u8],
    scratch: &mut MotionScratch,
  ) -> Result<(Vec<u8>, Vec<i16>), RowLayoutError> {
    let Ok(mut pixels) = seeded(PIXEL_PADDING, self.output_length);
    let Ok(mut predictors) = seeded(PREDICTOR_PADDING, self.output_length);
    let output_pixels = PlaneMut::new(
      &mut pixels,
      self.extent,
      self.output_origin,
      self.output_pitch,
    )?;
    let paint = Prediction::new(output_pixels, input, self.origin, self.pitch, self.filter)?;
    (table.put)(paint, scratch)?;
    let output_predictors = PlaneMut::new(
      &mut predictors,
      self.extent,
      self.output_origin,
      self.output_pitch,
    )?;
    let prepare = Prediction::new(
      output_predictors,
      input,
      self.origin,
      self.pitch,
      self.filter,
    )?;
    (table.prep)(prepare, scratch)?;

    Ok((pixels, predictors))
  }

  fn check(
    &self,
    backends: &[(&str, MotionCompensation)],
    scratch: &mut MotionScratch,
    filter: Filter2d,
    sampling: UnscaledSampling,
  ) -> Rav1dResult {
    let [input, with_other_padding] = &self.input;
    let (expected, active) = self.check_active(scratch, input)?;

    assert!(active.iter().zip(expected.0.iter().zip(&expected.1)).all(
      |(&is_active, (&byte, &word))| {
        matches!(
          (is_active, byte, word),
          (true, ..) | (_, PIXEL_PADDING, PREDICTOR_PADDING)
        )
      }
    ));

    for &(backend, table) in backends {
      let actual = self
        .render(table, with_other_padding, scratch)
        .map_err(|_| EINVAL)?;
      assert_eq!(
        actual,
        expected,
        "{backend}, filter {}, size {:?}, phase {:?}, pitch {}",
        filter.ordinal(),
        sampling.size,
        sampling.phase,
        self.pitch
      );
    }

    Ok(())
  }

  fn check_active(
    &self,
    scratch: &mut MotionScratch,
    input: &[u8],
  ) -> Result<((Vec<u8>, Vec<i16>), Vec<bool>), crate::src::error::Rav1dError> {
    let expected = self
      .render(MotionCompensation::default(), input, scratch)
      .map_err(|_| EINVAL)?;
    let Ok(mut active) = seeded(false, self.output_length);
    let layout =
      RowLayout::new(self.extent, self.output_origin, self.output_pitch).map_err(|_| EINVAL)?;
    let active_rows = layout.rows_mut(&mut active).map_err(|_| EINVAL)?;

    for row in active_rows {
      row.fill(true);
    }

    Ok((expected, active))
  }
}

#[test]
fn eight_tap_backends_match_scalar_over_phases_filters_and_odd_strides() -> Rav1dResult {
  use console_core_computer_concepts::Equality;

  let mut backends = vec![("scalar", MotionCompensation::default())];
  #[cfg(target_arch = "x86_64")]
  let candidates = [("AVX2", CpuFlags::AVX2), ("AVX-512", CpuFlags::AVX512ICL)];
  #[cfg(target_arch = "aarch64")]
  let candidates = [("NEON", CpuFlags::NEON)];
  #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
  let candidates: [(&str, CpuFlags); 0] = [];
  let scalar = MotionCompensation::default();

  for (name, mask) in candidates {
    let Ok(flags) = flags_for_mask(mask.bits());
    let Ok(table) = Rav1dMCDSPContext::init(flags);

    match Equality::from(core::ptr::fn_addr_eq(table.put, scalar.put)) {
      Equality::Equal => {}
      Equality::Unequal => backends.push((name, table)),
    }
  }

  let mut scratch = MotionScratch::new_box_zeroed().map_err(|_| EINVAL)?;

  for filter in FILTERS {
    for size in [
      Size {
        width: 2,
        height: 8,
      },
      Size {
        width: 8,
        height: 4,
      },
    ] {
      for x in 0..16 {
        for y in 0..16 {
          let sampling = UnscaledSampling {
            size,
            phase: Point { x, y },
          };
          let order = match x.wrapping_add(y).wrapping_rem(2) {
            0 => RowOrder::Reverse,
            _ => RowOrder::Forward,
          };
          let fixture = Fixture::new(sampling, filter, order)?;
          fixture.check(&backends, &mut scratch, filter, sampling)?;
        }
      }
    }

    for width in [4, 16, 23, 31, 32, 63, 64, 127, 128] {
      for (x, y) in [(0, 0), (0, 7), (1, 0), (3, 10), (15, 15)] {
        let size = Size {
          width,
          height: width,
        };
        let sampling = UnscaledSampling {
          size,
          phase: Point { x, y },
        };

        for order in [RowOrder::Forward, RowOrder::Reverse] {
          let fixture = Fixture::new(sampling, filter, order)?;
          fixture.check(&backends, &mut scratch, filter, sampling)?;
        }
      }
    }
  }

  eprintln!(
    "Checked: {:?}",
    backends.iter().map(|(name, _)| *name).collect::<Vec<_>>()
  );
  Ok(())
}

#[test]
fn eight_tap_rejects_truncated_source_before_writing() -> Result<(), RowLayoutError> {
  let Ok(horizontal) = console_core_aomedia_video_1_digital_signal_processing::taps(
    console_core_aomedia_video_1_digital_signal_processing::TapTable::Sharp,
    4,
  );
  let filter = EightTap {
    horizontal,
    vertical: None,
  };
  let extent = Size {
    width: 4,
    height: 1,
  };
  let mut pixels = [0x27; 4];
  let target = PlaneMut::new(&mut pixels, extent, 0, 4)?;
  assert!(matches!(
    Prediction::new(target, &[0x91; 10], 3, 11, filter),
    Err(RowLayoutError::Bounds)
  ));
  assert_eq!(pixels, [0x27; 4]);
  Ok(())
}
