use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_number_conversion::{fixed_index, index};
use core::arch::x86_64::*;
use core::convert::Infallible;

#[inline]
fn u16_bits(value: u16) -> Result<i16, Infallible> {
  Ok(i16::from_le_bytes(value.to_le_bytes()))
}

#[target_feature(enable = "avx2")]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "Each destination chunk holds four four-byte pixels, exactly one unaligned sixteen-byte load and store"
  )
)]
pub(super) fn source_over_solid_bgra_avx2(
  pixel: [u8; 4],
  coverage: u8,
  destination: &mut [[u8; 4]],
) -> Result<u64, Infallible> {
  let alpha = u16::from(coverage);
  let uncovered = 255_u16.within_limits_subtract(alpha);
  let Ok(uncovered_bits) = u16_bits(uncovered);
  let uncovered_lanes = _mm256_set1_epi16(uncovered_bits);
  let [c0, c1, c2, c3] = pixel.map(|channel| {
    let Ok(bits) = u16_bits(
      u16::from(channel)
        .within_limits_multiply(alpha)
        .within_limits_add(128),
    );
    bits
  });
  let src_bias = _mm256_setr_epi16(
    c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3,
  );
  let chunks = destination.as_chunks_mut::<4>().0;
  let Ok(chunk_count) = fixed_index(chunks.len());

  for chunk in chunks {
    // SAFETY: Four four-byte pixels cover the entire 16-byte load.
    let dst = unsafe { _mm_loadu_si128(chunk.as_ptr().cast()) };
    let dst16 = _mm256_cvtepu8_epi16(dst);
    let rounded = _mm256_add_epi16(_mm256_mullo_epi16(dst16, uncovered_lanes), src_bias);
    let out16 =
      _mm256_srli_epi16::<8>(_mm256_add_epi16(rounded, _mm256_srli_epi16::<8>(rounded)));
    let packed = _mm_packus_epi16(
      _mm256_castsi256_si128(out16),
      _mm256_extracti128_si256::<1>(out16),
    );

    // SAFETY: Four four-byte pixels cover the entire 16-byte store.
    unsafe { _mm_storeu_si128(chunk.as_mut_ptr().cast(), packed) };
  }

  Ok(chunk_count.wrapping_mul(4))
}

#[target_feature(enable = "avx2,avx512f,avx512bw")]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "Each destination chunk holds eight four-byte pixels, exactly one unaligned thirty-two-byte load and store"
  )
)]
pub(super) fn source_over_solid_bgra_avx512(
  pixel: [u8; 4],
  coverage: u8,
  destination: &mut [[u8; 4]],
) -> Result<u64, Infallible> {
  let alpha = u16::from(coverage);
  let uncovered = 255_u16.within_limits_subtract(alpha);
  let Ok(uncovered_bits) = u16_bits(uncovered);
  let uncovered_lanes = _mm512_set1_epi16(uncovered_bits);
  let [c0, c1, c2, c3] = pixel.map(|channel| {
    let Ok(bits) = u16_bits(
      u16::from(channel)
        .within_limits_multiply(alpha)
        .within_limits_add(128),
    );
    bits
  });
  let bias128 = _mm_setr_epi16(c0, c1, c2, c3, c0, c1, c2, c3);
  let src_bias = _mm512_broadcast_i32x4(bias128);
  let (chunks, tail) = destination.as_chunks_mut::<8>();
  let Ok(chunk_count) = fixed_index(chunks.len());

  for chunk in chunks {
    // SAFETY: Eight four-byte pixels cover the entire 32-byte load.
    let dst = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast()) };
    let dst16 = _mm512_cvtepu8_epi16(dst);
    let rounded = _mm512_add_epi16(_mm512_mullo_epi16(dst16, uncovered_lanes), src_bias);
    let out16 =
      _mm512_srli_epi16::<8>(_mm512_add_epi16(rounded, _mm512_srli_epi16::<8>(rounded)));
    let packed = _mm512_cvtusepi16_epi8(out16);

    // SAFETY: Eight four-byte pixels cover the entire 32-byte store.
    unsafe { _mm256_storeu_si256(chunk.as_mut_ptr().cast(), packed) };
  }

  let Ok(remainder) = source_over_solid_bgra_avx2(pixel, coverage, tail);

  Ok(chunk_count.wrapping_mul(8).wrapping_add(remainder))
}

#[target_feature(enable = "avx2")]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "Each destination half-chunk holds four four-byte pixels, exactly one unaligned sixteen-byte load and store"
  )
)]
pub(super) fn source_over_mask_bgra_avx2(
  coverage: &[u8],
  tint: [u8; 4],
  destination: &mut [[u8; 4]],
) -> Result<u64, Infallible> {
  let alpha_expand = _mm256_setr_epi8(
    0, -1, 0, -1, 0, -1, 0, -1, 1, -1, 1, -1, 1, -1, 1, -1, 2, -1, 2, -1, 2, -1, 2, -1, 3, -1, 3,
    -1, 3, -1, 3, -1,
  );
  let byte = _mm256_set1_epi16(255);
  let half = _mm256_set1_epi16(128);
  let [t0, t1, t2, t3] = tint.map(i16::from);
  let tint_lanes = _mm256_setr_epi16(
    t0, t1, t2, t3, t0, t1, t2, t3, t0, t1, t2, t3, t0, t1, t2, t3,
  );
  let cov_chunks = coverage.as_chunks::<8>().0;
  let dst_chunks = destination.as_chunks_mut::<8>().0;
  let groups = cov_chunks.iter().zip(dst_chunks);
  let Ok(group_count) = fixed_index(groups.len());

  'groups: for (cov_group, dst_group) in groups {
    match u64::from_le_bytes(*cov_group) {
      0 => continue 'groups,
      u64::MAX => {
        dst_group.fill(tint);
        continue 'groups;
      }
      _ => {}
    }

    let [cov_lo, cov_hi] = match cov_group.as_chunks::<4>().0 {
      [lo, hi] => [*lo, *hi],
      _unexpected_shape => continue 'groups,
    };
    let [dst_lo, dst_hi] = match dst_group.as_chunks_mut::<4>().0 {
      [lo, hi] => [lo, hi],
      _unexpected_shape => continue 'groups,
    };

    'halves: for (cov_four, target) in [(cov_lo, dst_lo), (cov_hi, dst_hi)] {
      match u32::from_le_bytes(cov_four) {
        0 => continue 'halves,
        u32::MAX => {
          target.fill(tint);
          continue 'halves;
        }
        _ => {}
      }

      let raw = _mm_cvtsi32_si128(i32::from_le_bytes(cov_four));
      let alpha = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(raw), alpha_expand);
      let src_p = _mm256_add_epi16(_mm256_mullo_epi16(tint_lanes, alpha), half);
      let src = _mm256_srli_epi16::<8>(_mm256_add_epi16(src_p, _mm256_srli_epi16::<8>(src_p)));

      // SAFETY: Four four-byte pixels cover the entire 16-byte load.
      let dst = unsafe { _mm_loadu_si128(target.as_ptr().cast()) };
      let dst16 = _mm256_cvtepu8_epi16(dst);
      let inv = _mm256_sub_epi16(byte, alpha);
      let dst_p = _mm256_add_epi16(_mm256_mullo_epi16(dst16, inv), half);
      let dst_s = _mm256_srli_epi16::<8>(_mm256_add_epi16(dst_p, _mm256_srli_epi16::<8>(dst_p)));
      let sum = _mm256_add_epi16(src, dst_s);
      let packed = _mm_packus_epi16(
        _mm256_castsi256_si128(sum),
        _mm256_extracti128_si256::<1>(sum),
      );

      // SAFETY: Four four-byte pixels cover the entire 16-byte store.
      unsafe { _mm_storeu_si128(target.as_mut_ptr().cast(), packed) };
    }
  }

  let written = group_count.wrapping_mul(8);
  let Ok(at) = index(written);

  match (
    coverage.get(at..).and_then(<[u8]>::first_chunk::<4>),
    destination
      .get_mut(at..)
      .and_then(<[[u8; 4]]>::first_chunk_mut::<4>),
  ) {
    (Some(cov_four), Some(target)) => {
      match u32::from_le_bytes(*cov_four) {
        0 => return Ok(written.wrapping_add(4)),
        u32::MAX => {
          target.fill(tint);
          return Ok(written.wrapping_add(4));
        }
        _ => {}
      }

      let raw = _mm_cvtsi32_si128(i32::from_le_bytes(*cov_four));
      let alpha = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(raw), alpha_expand);
      let src_p = _mm256_add_epi16(_mm256_mullo_epi16(tint_lanes, alpha), half);
      let src = _mm256_srli_epi16::<8>(_mm256_add_epi16(src_p, _mm256_srli_epi16::<8>(src_p)));

      // SAFETY: Four four-byte pixels cover the entire 16-byte load.
      let dst = unsafe { _mm_loadu_si128(target.as_ptr().cast()) };
      let dst16 = _mm256_cvtepu8_epi16(dst);
      let inv = _mm256_sub_epi16(byte, alpha);
      let dst_p = _mm256_add_epi16(_mm256_mullo_epi16(dst16, inv), half);
      let dst_s = _mm256_srli_epi16::<8>(_mm256_add_epi16(dst_p, _mm256_srli_epi16::<8>(dst_p)));
      let sum = _mm256_add_epi16(src, dst_s);
      let packed = _mm_packus_epi16(
        _mm256_castsi256_si128(sum),
        _mm256_extracti128_si256::<1>(sum),
      );

      // SAFETY: Four four-byte pixels cover the entire 16-byte store.
      unsafe { _mm_storeu_si128(target.as_mut_ptr().cast(), packed) };

      Ok(written.wrapping_add(4))
    }
    _ => Ok(written),
  }
}

#[target_feature(enable = "avx2")]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "Each source load and each destination load or store uses an array chunk holding an entire sixteen-byte vector"
  )
)]
pub(super) fn source_over_rgba16(
  [r, g, b, a]: [&[u16; 16]; 4],
  pixels: &mut [[u8; 4]; 16],
) -> Result<(), Infallible> {
  let alpha_bytes = _mm256_setr_epi64x(
    0x0706_0706_0706_0706,
    0x0f0e_0f0e_0f0e_0f0e,
    0x0706_0706_0706_0706,
    0x0f0e_0f0e_0f0e_0f0e,
  );
  let byte = _mm256_set1_epi16(255);

  let [red, green, blue, alpha] = [r, g, b, a].map(|plane| plane.as_chunks::<8>().0);

  for ((chunk, (red_chunk, green_chunk)), (blue_chunk, alpha_chunk)) in pixels
    .as_chunks_mut::<8>()
    .0
    .iter_mut()
    .zip(red.iter().zip(green))
    .zip(blue.iter().zip(alpha))
  {
    let [red_lanes, green_lanes, blue_lanes, alpha_lanes] =
      [red_chunk, green_chunk, blue_chunk, alpha_chunk].map(|lanes| {
        // SAFETY: Each source chunk holds eight u16 lanes.
        unsafe { _mm_loadu_si128(lanes.as_ptr().cast()) }
      });
    let rg_lo = _mm_unpacklo_epi16(red_lanes, green_lanes);
    let ba_lo = _mm_unpacklo_epi16(blue_lanes, alpha_lanes);
    let rg_hi = _mm_unpackhi_epi16(red_lanes, green_lanes);
    let ba_hi = _mm_unpackhi_epi16(blue_lanes, alpha_lanes);
    let src_lo = _mm256_set_m128i(
      _mm_unpackhi_epi32(rg_lo, ba_lo),
      _mm_unpacklo_epi32(rg_lo, ba_lo),
    );
    let src_hi = _mm256_set_m128i(
      _mm_unpackhi_epi32(rg_hi, ba_hi),
      _mm_unpacklo_epi32(rg_hi, ba_hi),
    );

    let [first, second] = match chunk.as_chunks_mut::<4>().0 {
      [first, second] => [first, second],
      _unexpected_shape => return Ok(()),
    };

    for (src, target) in [(src_lo, first), (src_hi, second)] {
      // SAFETY: The group holds sixteen packed bytes.
      let dst = unsafe { _mm_loadu_si128(target.as_ptr().cast()) };
      let dst_2 = _mm256_cvtepu8_epi16(dst);
      let inverse = _mm256_sub_epi16(byte, _mm256_shuffle_epi8(src, alpha_bytes));
      let scaled =
        _mm256_srli_epi16::<8>(_mm256_add_epi16(_mm256_mullo_epi16(dst_2, inverse), byte));
      let sum = _mm256_and_si256(_mm256_add_epi16(src, scaled), byte);
      let packed = _mm_packus_epi16(
        _mm256_castsi256_si128(sum),
        _mm256_extracti128_si256::<1>(sum),
      );

      // SAFETY: The destination group holds sixteen packed bytes.
      unsafe { _mm_storeu_si128(target.as_mut_ptr().cast(), packed) };
    }
  }

  Ok(())
}
