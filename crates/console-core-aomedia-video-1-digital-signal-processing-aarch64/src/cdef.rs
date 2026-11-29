//! Direction sums for the AV1 constrained directional enhancement filter.

use archmage::intrinsics::aarch64 as safe_simd;
use archmage::rite;
use console_core_aomedia_video_1_digital_signal_processing::cdef::{
  DirectionBounds, DirectionSums,
};
use console_core_number_conversion::index;
use core::arch::aarch64::*;

#[rite(neon)]
fn accumulate8(
  sums: &mut [i16; 16],
  start: u8,
  samples: int16x8_t,
) -> Result<(), DirectionBounds> {
  let Ok(offset) = index(start);
  let remaining = sums.get_mut(offset..).ok_or(DirectionBounds)?;
  let chunk = remaining.first_chunk_mut::<8>().ok_or(DirectionBounds)?;
  let current = safe_simd::vld1q_s16(chunk);
  safe_simd::vst1q_s16(chunk, vaddq_s16(current, samples));

  Ok(())
}

#[rite(neon)]
fn accumulate4(
  sums: &mut [i16; 16],
  start: u8,
  samples: int16x4_t,
) -> Result<(), DirectionBounds> {
  let Ok(offset) = index(start);
  let remaining = sums.get_mut(offset..).ok_or(DirectionBounds)?;
  let chunk = remaining.first_chunk_mut::<4>().ok_or(DirectionBounds)?;
  let current = safe_simd::vld1_s16(chunk);
  safe_simd::vst1_s16(chunk, vadd_s16(current, samples));

  Ok(())
}

#[doc = "Scores eight centered rows loaded by the decoder while it holds the corresponding picture guards."]
#[inline]
#[rite(neon)]
pub fn find_cdef_direction(
  rows: &[int16x8_t; 8],
  variance: &mut u32,
) -> Result<i32, DirectionBounds> {
  let mut sums = DirectionSums::default();
  let [diagonal_0, diagonal_1] = &mut sums.diagonals;
  let [offset_0, offset_1, offset_2, offset_3] = &mut sums.offsets;
  let mut vertical = vdupq_n_s16(0);

  for (y, (&row, sum)) in (0..8_u8).zip(rows.iter().zip(&mut sums.horizontal)) {
    *sum = vaddvq_s16(row);
    vertical = vaddq_s16(vertical, row);
    let halves = vrev64q_s16(row);
    let backwards = vextq_s16::<4>(halves, halves);
    let half_y = y.wrapping_shr(1);
    accumulate8(diagonal_0, y, row)?;
    accumulate8(diagonal_1, y, backwards)?;
    accumulate8(offset_2, 3_u8.wrapping_sub(half_y), row)?;
    accumulate8(offset_3, half_y, row)?;

    let pairs = vget_low_s16(vpaddq_s16(row, row));
    accumulate4(offset_0, y, pairs)?;
    accumulate4(offset_1, y, vrev64_s16(pairs))?;
  }

  let mut vertical_sums = [0; 8];
  safe_simd::vst1q_s16(&mut vertical_sums, vertical);
  sums.finish(vertical_sums, variance)
}
