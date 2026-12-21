//! Direction sums for the AV1 constrained directional enhancement filter.

use archmage::intrinsics::x86_64;
use archmage::{Desktop64, arcane, rite};
use console_core_aomedia_video_1_digital_signal_processing_scalar::cdef::{
  DirectionBounds, DirectionSums,
};
use console_core_number_conversion::index;
use core::arch::x86_64::*;

#[rite]
fn accumulate_direction8(
  _token: Desktop64,
  sums: &mut [i16; 16],
  start: u8,
  row: __m128i,
) -> Result<(), DirectionBounds> {
  let Ok(offset) = index(start);
  let remaining = sums.get_mut(offset..).ok_or(DirectionBounds)?;
  let chunk = remaining.first_chunk_mut::<8>().ok_or(DirectionBounds)?;
  let current = x86_64::_mm_loadu_si128(chunk);
  x86_64::_mm_storeu_si128(chunk, _mm_add_epi16(current, row));

  Ok(())
}

fn accumulate_direction4(
  sums: &mut [i16; 16],
  start: u8,
  samples: [i16; 4],
) -> Result<(), DirectionBounds> {
  let Ok(offset) = index(start);
  let remaining = sums.get_mut(offset..).ok_or(DirectionBounds)?;
  let chunk = remaining.first_chunk_mut::<4>().ok_or(DirectionBounds)?;

  for (sum, sample) in chunk.iter_mut().zip(samples) {
    *sum = sum.wrapping_add(sample);
  }

  Ok(())
}

#[doc = "Scores eight centered rows supplied by the decoder while it holds the corresponding picture guards."]
#[inline]
#[arcane]
pub fn find_cdef_direction<E: From<DirectionBounds>>(
  token: Desktop64,
  variance: &mut u32,
  read_row: impl Fn(u8) -> Result<__m128i, E>,
) -> Result<i32, E> {
  let mut sums = DirectionSums::default();
  let [diagonal_0, diagonal_1] = &mut sums.diagonals;
  let [offset_0, offset_1, offset_2, offset_3] = &mut sums.offsets;
  let mut vertical = _mm_setzero_si128();

  for (y, sum) in (0..8_u8).zip(&mut sums.horizontal) {
    let row = read_row(y)?;
    let mut pixels = [0_i16; 8];
    x86_64::_mm_storeu_si128(&mut pixels, row);
    *sum = pixels.into_iter().fold(0_i16, i16::wrapping_add);
    vertical = _mm_add_epi16(vertical, row);

    let reverse = _mm_shuffle_epi8(
      row,
      _mm_set_epi8(1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14),
    );
    let half_y = y.wrapping_shr(1);
    accumulate_direction8(token, diagonal_0, y, row)?;
    accumulate_direction8(token, diagonal_1, y, reverse)?;
    accumulate_direction8(token, offset_2, 3_u8.wrapping_sub(half_y), row)?;
    accumulate_direction8(token, offset_3, half_y, row)?;

    let mut pairs = [0_i16; 8];
    x86_64::_mm_storeu_si128(&mut pairs, _mm_hadd_epi16(row, row));
    let [first, second, third, fourth, ..] = pairs;
    accumulate_direction4(offset_0, y, [first, second, third, fourth])?;
    accumulate_direction4(offset_1, y, [fourth, third, second, first])?;
  }

  let mut vertical_sums = [0; 8];
  x86_64::_mm_storeu_si128(&mut vertical_sums, vertical);
  sums.finish(vertical_sums, variance).map_err(E::from)
}
