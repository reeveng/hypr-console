//! High-bit-depth (10/12-bit) inverse transforms on aarch64, in 32-bit lanes.
//!
//! # Why this module exists separately from `itx_arm_neon_*`
//!
//! The `itx_arm_neon_{4x4,8x8,16x16,32,64,rect,rect_large,large_rect}` kernels
//! are ports of dav1d's `itx.S`, which keeps the transform state in `int16x8_t`
//! — legal at 8bpc, where the spec's row/column clips are exactly
//! `i16::MIN..=i16::MAX`. At 10/12bpc the clips widen to `(!bitdepth_max) << 7`
//! / `<< 5`, so the state no longer fits in 16 bits. Those files nevertheless
//! define `*_16bpc_*` entry points that clamp to `i16` and run the same 16-bit
//! arithmetic; a `__simd_test_log` decode of the 4K 10-bit vector logged 5,038
//! `ITX_MISMATCH` for 16x16 alone, `nbad = 256` (every pixel of the block) on
//! 3,814 of them. They are not wired into `itxfm_add_dispatch` for that reason.
//!
//! This module is the other half of that fix: instead of widening the 16-bit
//! ports, it vectorises the *generic* reference in `src/itx.rs` +
//! `src/itx_1d.rs` directly, in `int32x4_t` lanes. Four lanes = four
//! independent 1-D transforms, and every lane executes the identical i32
//! operation sequence the scalar reference executes — so bit-exactness is
//! structural, not empirical. The 2-D driver below is a line-by-line
//! transliteration of `src/itx.rs::inv_txfm_add`, and each 1-D kernel of the
//! matching `inv_*_1d_internal_c`.
//!
//! # Lane arrangement
//!
//! * Row pass: lanes are four **rows**. `coeff` is column-major
//!   (`coeff[y + x * sh]`), so four consecutive rows at one column index are
//!   *contiguous* — one `vld1q_s32` per transform input, no gather.
//! * The result is transposed 4x4 on the way into `tmp` (row-major), which is
//!   also where the reference's `iclip(tmp[i] + rnd >> shift)` step is folded.
//! * Column pass: lanes are four **columns**. `tmp[y * w + x]` makes four
//!   adjacent columns contiguous, so again one `vld1q_s32` per input.
//!
//! # Rounding-shift note
//!
//! `(a * k + 2048) >> 12` maps to `vrshrq_n_s32::<12>(vmulq_n_s32(a, k))`.
//! SRSHR computes the rounding addend without an intermediate overflow, while
//! the scalar `a * k + 2048` wraps. They differ only for a product within 2048
//! of `i32::MAX` — which the scalar reference cannot produce for a conformant
//! stream (`src/itx_1d.rs` is the conformance oracle and a debug build of it
//! panics on overflow). The parity sweep in `itx_arm_parity.rs` and the
//! 766-vector corpus are what hold that claim.

//!
//! The 2-D dispatcher specializes the nine supported 4-, 8-, and 16-point
//! width and height combinations. Fixed row and column array sizes let LLVM
//! keep the lanes in registers. Four vectors suffice for a 4x4 pass, which
//! accounted for 181,768 of 272,949 high-bit-depth transform calls in the
//! 3840x2160 10-bit vector's shape census. The 32- and 64-point cases use the
//! scalar reference. The SIMD kernel emits residuals first so pixel addition
//! can borrow one destination row at a time.

#![cfg_attr(not(feature = "unchecked"), forbid(unsafe_code))]
#![cfg_attr(feature = "unchecked", deny(unsafe_code))]

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::*;

#[cfg(target_arch = "aarch64")]
use archmage::{Arm64, arcane, rite};

#[cfg(target_arch = "aarch64")]
use archmage::intrinsics::aarch64;
#[cfg(target_arch = "aarch64")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
  Dct,
  Adst,
  FlipAdst,
  Identity,
}

#[cfg(target_arch = "aarch64")]
type V = int32x4_t;
#[cfg(target_arch = "aarch64")]
use crate::src::{
  error::{Rav1dError, Rav1dResult},
  levels,
};
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn clip4(v: V, min: V, max: V) -> V {
  vminq_s32(vmaxq_s32(v, min), max)
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn m12(a: V, ka: i32) -> V {
  vrshrq_n_s32::<12>(vmulq_n_s32(a, ka))
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn mm12(a: V, ka: i32, b: V, kb: i32) -> V {
  vrshrq_n_s32::<12>(vmlaq_n_s32(vmulq_n_s32(a, ka), b, kb))
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn mm11(a: V, ka: i32, b: V, kb: i32) -> V {
  vrshrq_n_s32::<11>(vmlaq_n_s32(vmulq_n_s32(a, ka), b, kb))
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn m181(a: V) -> V {
  vrshrq_n_s32::<8>(vmulq_n_s32(a, 181))
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn dct4(c: &mut [V; 4], min: V, max: V) {
  let (in0, in1, in2, in3) = (
    match c {
      &mut [_explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );

  let t0 = m181(vaddq_s32(in0, in2));
  let t1 = m181(vsubq_s32(in0, in2));
  let t2 = vsubq_s32(
    mm12(
      in1,
      1567,
      in3,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3784, 4096)),
    ),
    in3,
  );
  let t3 = vaddq_s32(
    mm12(
      in1,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      in3,
      1567,
    ),
    in1,
  );

  *{
    let [_explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t0, t3), min, max);
  *{
    let [_, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t1, t2), min, max);
  *{
    let [_, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t1, t2), min, max);
  *{
    let [_, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t0, t3), min, max);
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn dct8(c: &mut [V; 8], min: V, max: V) {
  let mut e = [
    match c {
      &mut [_explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  ];
  dct4(&mut e, min, max);

  let (in1, in3, in5, in7) = (
    match c {
      &mut [_, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  );

  let t4a = vsubq_s32(
    mm12(
      in1,
      799,
      in7,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(4017, 4096)),
    ),
    in7,
  );
  let mut t5a = mm11(in5, 1703, in3, -1138);
  let mut t6a = mm11(in5, 1138, in3, 1703);
  let t7a = vaddq_s32(
    mm12(
      in1,
      ::core::primitive::i32::wrapping_sub(4017, 4096),
      in7,
      799,
    ),
    in1,
  );

  let t4 = clip4(vaddq_s32(t4a, t5a), min, max);
  t5a = clip4(vsubq_s32(t4a, t5a), min, max);
  let t7 = clip4(vaddq_s32(t7a, t6a), min, max);
  t6a = clip4(vsubq_s32(t7a, t6a), min, max);

  let t5 = m181(vsubq_s32(t6a, t5a));
  let t6 = m181(vaddq_s32(t6a, t5a));

  let (t0, t1, t2, t3) = (
    match e {
      [_explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );

  *{
    let [_explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t0, t7), min, max);
  *{
    let [_, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t1, t6), min, max);
  *{
    let [_, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t2, t5), min, max);
  *{
    let [_, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t3, t4), min, max);
  *{
    let [_, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t3, t4), min, max);
  *{
    let [_, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t2, t5), min, max);
  *{
    let [_, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t1, t6), min, max);
  *{
    let [_, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t0, t7), min, max);
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn dct16(c: &mut [V; 16], min: V, max: V) {
  let mut e = [
    match c {
      &mut [_explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _explicit_element,
        ..,
      ] => _explicit_element,
    },
  ];
  dct8(&mut e, min, max);

  let (in1, in3, in5, in7) = (
    match c {
      &mut [_, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (in9, in11, in13, in15) = (
    match c {
      &mut [_, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [_, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &mut [
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _explicit_element,
        ..,
      ] => _explicit_element,
    },
  );

  let mut t8a = vsubq_s32(
    mm12(
      in1,
      401,
      in15,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(4076, 4096)),
    ),
    in15,
  );
  let mut t9a = mm11(in9, 1583, in7, -1299);
  let mut t10a = vsubq_s32(
    mm12(
      in5,
      1931,
      in11,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3612, 4096)),
    ),
    in11,
  );
  let mut t11a = vaddq_s32(
    mm12(
      in13,
      ::core::primitive::i32::wrapping_sub(3920, 4096),
      in3,
      -1189,
    ),
    in13,
  );
  let mut t12a = vaddq_s32(
    mm12(
      in13,
      1189,
      in3,
      ::core::primitive::i32::wrapping_sub(3920, 4096),
    ),
    in3,
  );
  let mut t13a = vaddq_s32(
    mm12(
      in5,
      ::core::primitive::i32::wrapping_sub(3612, 4096),
      in11,
      1931,
    ),
    in5,
  );
  let mut t14a = mm11(in9, 1299, in7, 1583);
  let mut t15a = vaddq_s32(
    mm12(
      in1,
      ::core::primitive::i32::wrapping_sub(4076, 4096),
      in15,
      401,
    ),
    in1,
  );

  let t8 = clip4(vaddq_s32(t8a, t9a), min, max);
  let mut t9 = clip4(vsubq_s32(t8a, t9a), min, max);
  let mut t10 = clip4(vsubq_s32(t11a, t10a), min, max);
  let mut t11 = clip4(vaddq_s32(t11a, t10a), min, max);
  let mut t12 = clip4(vaddq_s32(t12a, t13a), min, max);
  let mut t13 = clip4(vsubq_s32(t12a, t13a), min, max);
  let mut t14 = clip4(vsubq_s32(t15a, t14a), min, max);
  let t15 = clip4(vaddq_s32(t15a, t14a), min, max);

  t9a = vsubq_s32(
    mm12(
      t14,
      1567,
      t9,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3784, 4096)),
    ),
    t9,
  );
  t14a = vaddq_s32(
    mm12(
      t14,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t9,
      1567,
    ),
    t14,
  );

  t10a = vsubq_s32(
    vrshrq_n_s32::<12>(vnegq_s32(vmlaq_n_s32(
      vmulq_n_s32(t13, ::core::primitive::i32::wrapping_sub(3784, 4096)),
      t10,
      1567,
    ))),
    t13,
  );
  t13a = vsubq_s32(
    mm12(
      t13,
      1567,
      t10,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3784, 4096)),
    ),
    t10,
  );
  t8a = clip4(vaddq_s32(t8, t11), min, max);
  t9 = clip4(vaddq_s32(t9a, t10a), min, max);
  t10 = clip4(vsubq_s32(t9a, t10a), min, max);
  t11a = clip4(vsubq_s32(t8, t11), min, max);
  t12a = clip4(vsubq_s32(t15, t12), min, max);
  t13 = clip4(vsubq_s32(t14a, t13a), min, max);
  t14 = clip4(vaddq_s32(t14a, t13a), min, max);
  t15a = clip4(vaddq_s32(t15, t12), min, max);

  t10a = m181(vsubq_s32(t13, t10));
  t13a = m181(vaddq_s32(t13, t10));
  t11 = m181(vsubq_s32(t12a, t11a));
  t12 = m181(vaddq_s32(t12a, t11a));

  let (t0, t1, t2, t3) = (
    match e {
      [_explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (t4, t5, t6, t7) = (
    match e {
      [_, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match e {
      [_, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  );

  *{
    let [_explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t0, t15a), min, max);
  *{
    let [_, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t1, t14), min, max);
  *{
    let [_, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t2, t13a), min, max);
  *{
    let [_, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t3, t12), min, max);
  *{
    let [_, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t4, t11), min, max);
  *{
    let [_, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t5, t10a), min, max);
  *{
    let [_, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t6, t9), min, max);
  *{
    let [_, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vaddq_s32(t7, t8a), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t7, t8a), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t6, t9), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t5, t10a), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t4, t11), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t3, t12), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t2, t13a), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t1, t14), min, max);
  *{
    let [
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _explicit_part,
      ..,
    ] = &mut *c;
    _explicit_part
  } = clip4(vsubq_s32(t0, t15a), min, max);
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn adst4_core(c: &[V; 4]) -> [V; 4] {
  let (in0, in1, in2, in3) = (
    match c {
      &[_explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );

  let mut a = vmulq_n_s32(in0, 1321);
  a = vmlaq_n_s32(a, in2, ::core::primitive::i32::wrapping_sub(3803, 4096));
  a = vmlaq_n_s32(a, in3, ::core::primitive::i32::wrapping_sub(2482, 4096));
  a = vmlaq_n_s32(a, in1, ::core::primitive::i32::wrapping_sub(3344, 4096));
  let o0 = vaddq_s32(vaddq_s32(vaddq_s32(vrshrq_n_s32::<12>(a), in2), in3), in1);

  let mut b = vmulq_n_s32(in0, ::core::primitive::i32::wrapping_sub(2482, 4096));
  b = vmlsq_n_s32(b, in2, 1321);
  b = vmlsq_n_s32(b, in3, ::core::primitive::i32::wrapping_sub(3803, 4096));
  b = vmlaq_n_s32(b, in1, ::core::primitive::i32::wrapping_sub(3344, 4096));
  let o1 = vaddq_s32(vsubq_s32(vaddq_s32(vrshrq_n_s32::<12>(b), in0), in3), in1);

  let o2 = vrshrq_n_s32::<8>(vmulq_n_s32(vaddq_s32(vsubq_s32(in0, in2), in3), 209));

  let mut d = vmulq_n_s32(in0, ::core::primitive::i32::wrapping_sub(3803, 4096));
  d = vmlaq_n_s32(d, in2, ::core::primitive::i32::wrapping_sub(2482, 4096));
  d = vmlsq_n_s32(d, in3, 1321);
  d = vmlsq_n_s32(d, in1, ::core::primitive::i32::wrapping_sub(3344, 4096));
  let o3 = vsubq_s32(vaddq_s32(vaddq_s32(vrshrq_n_s32::<12>(d), in0), in2), in1);

  [o0, o1, o2, o3]
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn adst8_core(c: &[V; 8], min: V, max: V) -> [V; 8] {
  let (in0, in1, in2, in3) = (
    match c {
      &[_explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (in4, in5, in6, in7) = (
    match c {
      &[_, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  );

  let t0a = vaddq_s32(
    mm12(
      in7,
      ::core::primitive::i32::wrapping_sub(4076, 4096),
      in0,
      401,
    ),
    in7,
  );
  let t1a = vsubq_s32(
    mm12(
      in7,
      401,
      in0,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(4076, 4096)),
    ),
    in0,
  );
  let t2a = vaddq_s32(
    mm12(
      in5,
      ::core::primitive::i32::wrapping_sub(3612, 4096),
      in2,
      1931,
    ),
    in5,
  );
  let t3a = vsubq_s32(
    mm12(
      in5,
      1931,
      in2,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3612, 4096)),
    ),
    in2,
  );
  let mut t4a = mm11(in3, 1299, in4, 1583);
  let mut t5a = mm11(in3, 1583, in4, -1299);
  let mut t6a = vaddq_s32(
    mm12(
      in1,
      1189,
      in6,
      ::core::primitive::i32::wrapping_sub(3920, 4096),
    ),
    in6,
  );
  let mut t7a = vaddq_s32(
    mm12(
      in1,
      ::core::primitive::i32::wrapping_sub(3920, 4096),
      in6,
      -1189,
    ),
    in1,
  );

  let t0 = clip4(vaddq_s32(t0a, t4a), min, max);
  let t1 = clip4(vaddq_s32(t1a, t5a), min, max);
  let mut t2 = clip4(vaddq_s32(t2a, t6a), min, max);
  let mut t3 = clip4(vaddq_s32(t3a, t7a), min, max);
  let t4 = clip4(vsubq_s32(t0a, t4a), min, max);
  let t5 = clip4(vsubq_s32(t1a, t5a), min, max);
  let mut t6 = clip4(vsubq_s32(t2a, t6a), min, max);
  let mut t7 = clip4(vsubq_s32(t3a, t7a), min, max);

  t4a = vaddq_s32(
    mm12(
      t4,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t5,
      1567,
    ),
    t4,
  );
  t5a = vsubq_s32(
    mm12(
      t4,
      1567,
      t5,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3784, 4096)),
    ),
    t5,
  );
  t6a = vaddq_s32(
    mm12(
      t7,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t6,
      -1567,
    ),
    t7,
  );
  t7a = vaddq_s32(
    mm12(
      t7,
      1567,
      t6,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
    ),
    t6,
  );

  let mut o = [vdupq_n_s32(0); 8];
  *{
    let [_explicit_part, ..] = &mut o;
    _explicit_part
  } = clip4(vaddq_s32(t0, t2), min, max);
  *{
    let [_, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(clip4(vaddq_s32(t1, t3), min, max));
  t2 = clip4(vsubq_s32(t0, t2), min, max);
  t3 = clip4(vsubq_s32(t1, t3), min, max);
  *{
    let [_, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(clip4(vaddq_s32(t4a, t6a), min, max));
  *{
    let [_, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = clip4(vaddq_s32(t5a, t7a), min, max);
  t6 = clip4(vsubq_s32(t4a, t6a), min, max);
  t7 = clip4(vsubq_s32(t5a, t7a), min, max);

  *{
    let [_, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(m181(vaddq_s32(t2, t3)));
  *{
    let [_, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = m181(vsubq_s32(t2, t3));
  *{
    let [_, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = m181(vaddq_s32(t6, t7));
  *{
    let [_, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(m181(vsubq_s32(t6, t7)));
  o
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn adst16_core(c: &[V; 16], min: V, max: V) -> [V; 16] {
  let (in0, in1, in2, in3) = (
    match c {
      &[_explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (in4, in5, in6, in7) = (
    match c {
      &[_, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (in8, in9, in10, in11) = (
    match c {
      &[_, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (in12, in13, in14, in15) = (
    match c {
      &[_, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[_, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
    },
    match c {
      &[
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _explicit_element,
        ..,
      ] => _explicit_element,
    },
    match c {
      &[
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _explicit_element,
        ..,
      ] => _explicit_element,
    },
  );

  let mut t0 = vaddq_s32(
    mm12(
      in15,
      ::core::primitive::i32::wrapping_sub(4091, 4096),
      in0,
      201,
    ),
    in15,
  );
  let mut t1 = vsubq_s32(
    mm12(
      in15,
      201,
      in0,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(4091, 4096)),
    ),
    in0,
  );
  let mut t2 = vaddq_s32(
    mm12(
      in13,
      ::core::primitive::i32::wrapping_sub(3973, 4096),
      in2,
      995,
    ),
    in13,
  );
  let mut t3 = vsubq_s32(
    mm12(
      in13,
      995,
      in2,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3973, 4096)),
    ),
    in2,
  );
  let mut t4 = vaddq_s32(
    mm12(
      in11,
      ::core::primitive::i32::wrapping_sub(3703, 4096),
      in4,
      1751,
    ),
    in11,
  );
  let mut t5 = vsubq_s32(
    mm12(
      in11,
      1751,
      in4,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3703, 4096)),
    ),
    in4,
  );
  let mut t6 = mm11(in9, 1645, in6, 1220);
  let mut t7 = mm11(in9, 1220, in6, -1645);
  let mut t8 = vaddq_s32(
    mm12(
      in7,
      2751,
      in8,
      ::core::primitive::i32::wrapping_sub(3035, 4096),
    ),
    in8,
  );
  let mut t9 = vaddq_s32(
    mm12(
      in7,
      ::core::primitive::i32::wrapping_sub(3035, 4096),
      in8,
      -2751,
    ),
    in7,
  );
  let mut t10 = vaddq_s32(
    mm12(
      in5,
      2106,
      in10,
      ::core::primitive::i32::wrapping_sub(3513, 4096),
    ),
    in10,
  );
  let mut t11 = vaddq_s32(
    mm12(
      in5,
      ::core::primitive::i32::wrapping_sub(3513, 4096),
      in10,
      -2106,
    ),
    in5,
  );
  let mut t12 = vaddq_s32(
    mm12(
      in3,
      1380,
      in12,
      ::core::primitive::i32::wrapping_sub(3857, 4096),
    ),
    in12,
  );
  let mut t13 = vaddq_s32(
    mm12(
      in3,
      ::core::primitive::i32::wrapping_sub(3857, 4096),
      in12,
      -1380,
    ),
    in3,
  );
  let mut t14 = vaddq_s32(
    mm12(
      in1,
      601,
      in14,
      ::core::primitive::i32::wrapping_sub(4052, 4096),
    ),
    in14,
  );
  let mut t15 = vaddq_s32(
    mm12(
      in1,
      ::core::primitive::i32::wrapping_sub(4052, 4096),
      in14,
      -601,
    ),
    in1,
  );

  let t0a = clip4(vaddq_s32(t0, t8), min, max);
  let t1a = clip4(vaddq_s32(t1, t9), min, max);
  let mut t2a = clip4(vaddq_s32(t2, t10), min, max);
  let mut t3a = clip4(vaddq_s32(t3, t11), min, max);
  let mut t4a = clip4(vaddq_s32(t4, t12), min, max);
  let mut t5a = clip4(vaddq_s32(t5, t13), min, max);
  let mut t6a = clip4(vaddq_s32(t6, t14), min, max);
  let mut t7a = clip4(vaddq_s32(t7, t15), min, max);
  let mut t8a = clip4(vsubq_s32(t0, t8), min, max);
  let mut t9a = clip4(vsubq_s32(t1, t9), min, max);
  let mut t10a = clip4(vsubq_s32(t2, t10), min, max);
  let mut t11a = clip4(vsubq_s32(t3, t11), min, max);
  let mut t12a = clip4(vsubq_s32(t4, t12), min, max);
  let mut t13a = clip4(vsubq_s32(t5, t13), min, max);
  let mut t14a = clip4(vsubq_s32(t6, t14), min, max);
  let mut t15a = clip4(vsubq_s32(t7, t15), min, max);

  t8 = vaddq_s32(
    mm12(
      t8a,
      ::core::primitive::i32::wrapping_sub(4017, 4096),
      t9a,
      799,
    ),
    t8a,
  );
  t9 = vsubq_s32(
    mm12(
      t8a,
      799,
      t9a,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(4017, 4096)),
    ),
    t9a,
  );
  t10 = vaddq_s32(
    mm12(
      t10a,
      2276,
      t11a,
      ::core::primitive::i32::wrapping_sub(3406, 4096),
    ),
    t11a,
  );
  t11 = vaddq_s32(
    mm12(
      t10a,
      ::core::primitive::i32::wrapping_sub(3406, 4096),
      t11a,
      -2276,
    ),
    t10a,
  );
  t12 = vaddq_s32(
    mm12(
      t13a,
      ::core::primitive::i32::wrapping_sub(4017, 4096),
      t12a,
      -799,
    ),
    t13a,
  );
  t13 = vaddq_s32(
    mm12(
      t13a,
      799,
      t12a,
      ::core::primitive::i32::wrapping_sub(4017, 4096),
    ),
    t12a,
  );
  t14 = vsubq_s32(
    mm12(
      t15a,
      2276,
      t14a,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3406, 4096)),
    ),
    t14a,
  );
  t15 = vaddq_s32(
    mm12(
      t15a,
      ::core::primitive::i32::wrapping_sub(3406, 4096),
      t14a,
      2276,
    ),
    t15a,
  );

  t0 = clip4(vaddq_s32(t0a, t4a), min, max);
  t1 = clip4(vaddq_s32(t1a, t5a), min, max);
  t2 = clip4(vaddq_s32(t2a, t6a), min, max);
  t3 = clip4(vaddq_s32(t3a, t7a), min, max);
  t4 = clip4(vsubq_s32(t0a, t4a), min, max);
  t5 = clip4(vsubq_s32(t1a, t5a), min, max);
  t6 = clip4(vsubq_s32(t2a, t6a), min, max);
  t7 = clip4(vsubq_s32(t3a, t7a), min, max);
  t8a = clip4(vaddq_s32(t8, t12), min, max);
  t9a = clip4(vaddq_s32(t9, t13), min, max);
  t10a = clip4(vaddq_s32(t10, t14), min, max);
  t11a = clip4(vaddq_s32(t11, t15), min, max);
  t12a = clip4(vsubq_s32(t8, t12), min, max);
  t13a = clip4(vsubq_s32(t9, t13), min, max);
  t14a = clip4(vsubq_s32(t10, t14), min, max);
  t15a = clip4(vsubq_s32(t11, t15), min, max);

  t4a = vaddq_s32(
    mm12(
      t4,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t5,
      1567,
    ),
    t4,
  );
  t5a = vsubq_s32(
    mm12(
      t4,
      1567,
      t5,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3784, 4096)),
    ),
    t5,
  );
  t6a = vaddq_s32(
    mm12(
      t7,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t6,
      -1567,
    ),
    t7,
  );
  t7a = vaddq_s32(
    mm12(
      t7,
      1567,
      t6,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
    ),
    t6,
  );
  t12 = vaddq_s32(
    mm12(
      t12a,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t13a,
      1567,
    ),
    t12a,
  );
  t13 = vsubq_s32(
    mm12(
      t12a,
      1567,
      t13a,
      ::core::primitive::i32::wrapping_neg(::core::primitive::i32::wrapping_sub(3784, 4096)),
    ),
    t13a,
  );
  t14 = vaddq_s32(
    mm12(
      t15a,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
      t14a,
      -1567,
    ),
    t15a,
  );
  t15 = vaddq_s32(
    mm12(
      t15a,
      1567,
      t14a,
      ::core::primitive::i32::wrapping_sub(3784, 4096),
    ),
    t14a,
  );

  let mut o = [vdupq_n_s32(0); 16];
  *{
    let [_explicit_part, ..] = &mut o;
    _explicit_part
  } = clip4(vaddq_s32(t0, t2), min, max);
  *{
    let [
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _explicit_part,
      ..,
    ] = &mut o;
    _explicit_part
  } = vnegq_s32(clip4(vaddq_s32(t1, t3), min, max));
  t2a = clip4(vsubq_s32(t0, t2), min, max);
  t3a = clip4(vsubq_s32(t1, t3), min, max);
  *{
    let [_, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(clip4(vaddq_s32(t4a, t6a), min, max));
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = clip4(vaddq_s32(t5a, t7a), min, max);
  t6 = clip4(vsubq_s32(t4a, t6a), min, max);
  t7 = clip4(vsubq_s32(t5a, t7a), min, max);
  *{
    let [_, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(clip4(vaddq_s32(t8a, t10a), min, max));
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = clip4(vaddq_s32(t9a, t11a), min, max);
  t10 = clip4(vsubq_s32(t8a, t10a), min, max);
  t11 = clip4(vsubq_s32(t9a, t11a), min, max);
  *{
    let [_, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = clip4(vaddq_s32(t12, t14), min, max);
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(clip4(vaddq_s32(t13, t15), min, max));
  t14a = clip4(vsubq_s32(t12, t14), min, max);
  t15a = clip4(vsubq_s32(t13, t15), min, max);

  *{
    let [_, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(m181(vaddq_s32(t2a, t3a)));
  *{
    let [_, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = m181(vsubq_s32(t2a, t3a));
  *{
    let [_, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = m181(vaddq_s32(t6, t7));
  *{
    let [_, _, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(m181(vsubq_s32(t6, t7)));
  *{
    let [_, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = m181(vaddq_s32(t10, t11));
  *{
    let [_, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(m181(vsubq_s32(t10, t11)));
  *{
    let [_, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = vnegq_s32(m181(vaddq_s32(t14a, t15a)));
  *{
    let [_, _, _, _, _, _, _, _, _, _, _explicit_part, ..] = &mut o;
    _explicit_part
  } = m181(vsubq_s32(t14a, t15a));
  o
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
#[inline(always)]
fn apply1d<const N: usize>(kind: Kind, v: &mut [V; N], min: V, max: V) {
  let n = N;

  match (kind, n) {
    (Kind::Dct, 4) => dct4((&mut v[..4]).try_into().unwrap(), min, max),
    (Kind::Dct, 8) => dct8((&mut v[..8]).try_into().unwrap(), min, max),
    (Kind::Dct, 16) => dct16((&mut v[..16]).try_into().unwrap(), min, max),
    (Kind::Adst, 4) => {
      let o = adst4_core((&v[..4]).try_into().unwrap());
      v[..4].copy_from_slice(&o);
    }
    (Kind::FlipAdst, 4) => {
      let o = adst4_core((&v[..4]).try_into().unwrap());

      for i in 0..4 {
        v[i] = o[::core::primitive::usize::wrapping_sub(3, i)];
      }
    }
    (Kind::Adst, 8) => {
      let o = adst8_core((&v[..8]).try_into().unwrap(), min, max);
      v[..8].copy_from_slice(&o);
    }
    (Kind::FlipAdst, 8) => {
      let o = adst8_core((&v[..8]).try_into().unwrap(), min, max);

      for i in 0..8 {
        v[i] = o[::core::primitive::usize::wrapping_sub(7, i)];
      }
    }
    (Kind::Adst, 16) => {
      let o = adst16_core((&v[..16]).try_into().unwrap(), min, max);
      v[..16].copy_from_slice(&o);
    }
    (Kind::FlipAdst, 16) => {
      let o = adst16_core((&v[..16]).try_into().unwrap(), min, max);

      for i in 0..16 {
        v[i] = o[::core::primitive::usize::wrapping_sub(15, i)];
      }
    }
    (Kind::Identity, 4) => {
      for e in v[..4].iter_mut() {
        *e = vaddq_s32(*e, m12(*e, 1697));
      }
    }
    (Kind::Identity, 8) => {
      for e in v[..8].iter_mut() {
        *e = vaddq_s32(*e, *e);
      }
    }
    (Kind::Identity, 16) => {
      for e in v[..16].iter_mut() {
        *e = vaddq_s32(vaddq_s32(*e, *e), vrshrq_n_s32::<11>(vmulq_n_s32(*e, 1697)));
      }
    }

    _ => unreachable!("itx_arm_hbd: no 1-D kernel for {kind:?} n={n}"),
  }
}
#[cfg(target_arch = "aarch64")]
#[rite(neon)]
fn transpose4x4(v: [V; 4]) -> [V; 4] {
  let a = vtrn1q_s32(
    match v {
      [_explicit_element, ..] => _explicit_element,
    },
    match v {
      [_, _explicit_element, ..] => _explicit_element,
    },
  );
  let b = vtrn2q_s32(
    match v {
      [_explicit_element, ..] => _explicit_element,
    },
    match v {
      [_, _explicit_element, ..] => _explicit_element,
    },
  );
  let c = vtrn1q_s32(
    match v {
      [_, _, _explicit_element, ..] => _explicit_element,
    },
    match v {
      [_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let d = vtrn2q_s32(
    match v {
      [_, _, _explicit_element, ..] => _explicit_element,
    },
    match v {
      [_, _, _, _explicit_element, ..] => _explicit_element,
    },
  );
  let (a64, b64) = (vreinterpretq_s64_s32(a), vreinterpretq_s64_s32(b));
  let (c64, d64) = (vreinterpretq_s64_s32(c), vreinterpretq_s64_s32(d));
  [
    vreinterpretq_s32_s64(vtrn1q_s64(a64, c64)),
    vreinterpretq_s32_s64(vtrn1q_s64(b64, d64)),
    vreinterpretq_s32_s64(vtrn2q_s64(a64, c64)),
    vreinterpretq_s32_s64(vtrn2q_s64(b64, d64)),
  ]
}
#[rite(neon)]
fn add_clip4(slot: &mut [u16; 4], delta: V, bd_max: V) {
  let cur = vreinterpretq_s32_u32(vmovl_u16(aarch64::vld1_u16(slot)));
  let sum = vminq_s32(vmaxq_s32(vaddq_s32(cur, delta), vdupq_n_s32(0)), bd_max);
  let out = vmovn_u32(vreinterpretq_u32_s32(sum));
  aarch64::vst1_u16(slot, out);
}

fn hbd_dc_value(w: usize, h: usize, shift: u32, mut dc: i32) -> i32 {
  let is_rect2 = w * 2 == h || h * 2 == w;
  let rnd: i32 = ::core::primitive::i32::wrapping_shr(1 << shift, 1_u32);

  match ::core::primitive::bool::then_some(is_rect2, ()) {
    ::core::option::Option::Some(()) => {
      dc = ::core::primitive::i32::wrapping_shr(
        ::core::primitive::i32::wrapping_mul(dc, 181) + 128,
        8_u32,
      );
    }
    ::core::option::Option::None => {}
  }

  dc = ::core::primitive::i32::wrapping_shr(
    ::core::primitive::i32::wrapping_mul(dc, 181) + 128,
    8_u32,
  );
  dc = ::core::primitive::i32::wrapping_add(dc, rnd) >> shift;
  ::core::primitive::i32::wrapping_shr(
    ::core::primitive::i32::wrapping_mul(dc, 181) + 128 + 2048,
    12_u32,
  )
}
#[arcane]
fn add_row(_token: Arm64, dst: &mut [u16], row: &[i32], bitdepth_max: i32) {
  let limit = vdupq_n_s32(bitdepth_max);
  let (pixels, _) = dst.as_chunks_mut::<4>();
  let (residuals, _) = row.as_chunks::<4>();

  for (slot, values) in pixels.iter_mut().zip(residuals) {
    let delta = vshrq_n_s32::<4>(vaddq_s32(aarch64::vld1q_s32(values), vdupq_n_s32(8)));
    add_clip4(slot, delta, limit);
  }
}

#[arcane]
fn add_dc(_token: Arm64, dst: &mut [u16], dc: i32, bitdepth_max: i32) {
  let limit = vdupq_n_s32(bitdepth_max);
  let delta = vdupq_n_s32(dc);
  let (pixels, _) = dst.as_chunks_mut::<4>();

  for slot in pixels {
    add_clip4(slot, delta, limit);
  }
}

pub(super) struct Block<'a, 'picture> {
  pub(super) token: Arm64,
  pub(super) dst: &'a mut crate::src::owned_recon::ReconDst<'picture>,
  pub(super) coeff: &'a mut [i32],
  pub(super) transform: u8,
  pub(super) eob: i32,
  pub(super) bitdepth_max: i32,
}

impl super::itx_block::Kernel for Block<'_, '_> {
  type Output = ();

  fn apply<const W: usize, const H: usize>(self, shift: u32) -> Rav1dResult {
    use crate::include::common::bitdepth::BitDepth16;
    let Self {
      token,
      dst,
      coeff,
      transform,
      eob,
      bitdepth_max,
    } = self;
    let settings = TransformSettings::new(transform, shift, bitdepth_max)?;
    let Ok(width) = console_core_number_conversion::fixed_index(W);
    let Ok(height) = console_core_number_conversion::fixed_index(H);
    let size = console_core_geometry::Size { width, height };

    match (transform, eob) {
      (levels::DCT_DCT, 0) | (_, ..0) => {
        let first = coeff.first_mut().ok_or(Rav1dError::EINVAL)?;
        let dc = hbd_dc_value(W, H, shift, *first);
        dst.for_rows_mut::<BitDepth16, _>(size, |_, pixels| {
          add_dc(token, pixels, dc, bitdepth_max)
        })?;
        *first = 0;
        Ok(())
      }
      _ => {
        let columns = super::itx_block::columns::<W, H>(coeff)?;
        let mut tmp = [[0_i32; W]; H];
        txfm_core(token, settings, columns, &mut tmp)?;
        dst.for_rows_mut::<BitDepth16, _>(size, |ordinal, pixels| {
          let Ok(y) = console_core_number_conversion::index(ordinal);
          add_row(token, pixels, &tmp[y], bitdepth_max)
        })?;
        columns.fill([0; H]);
        Ok(())
      }
    }
  }
}

impl TransformSettings {
  fn new(transform: u8, shift: u32, bitdepth_max: i32) -> Rav1dResult<Self> {
    let (second, first) = match transform {
      levels::IDTX => (Kind::Identity, Kind::Identity),
      levels::DCT_DCT => (Kind::Dct, Kind::Dct),
      levels::ADST_DCT => (Kind::Adst, Kind::Dct),
      levels::FLIPADST_DCT => (Kind::FlipAdst, Kind::Dct),
      levels::H_DCT => (Kind::Identity, Kind::Dct),
      levels::DCT_ADST => (Kind::Dct, Kind::Adst),
      levels::ADST_ADST => (Kind::Adst, Kind::Adst),
      levels::FLIPADST_ADST => (Kind::FlipAdst, Kind::Adst),
      levels::DCT_FLIPADST => (Kind::Dct, Kind::FlipAdst),
      levels::ADST_FLIPADST => (Kind::Adst, Kind::FlipAdst),
      levels::FLIPADST_FLIPADST => (Kind::FlipAdst, Kind::FlipAdst),
      levels::V_DCT => (Kind::Dct, Kind::Identity),
      levels::H_ADST => (Kind::Identity, Kind::Adst),
      levels::H_FLIPADST => (Kind::Identity, Kind::FlipAdst),
      levels::V_ADST => (Kind::Adst, Kind::Identity),
      levels::V_FLIPADST => (Kind::FlipAdst, Kind::Identity),

      _ => return Err(Rav1dError::EINVAL),
    };
    Ok(Self {
      first,
      second,
      shift,
      bitdepth_max,
    })
  }
}

struct TransformSettings {
  first: Kind,
  second: Kind,
  shift: u32,
  bitdepth_max: i32,
}

#[cfg(target_arch = "aarch64")]
#[arcane]
fn txfm_core<const W: usize, const H: usize>(
  _token: Arm64,
  TransformSettings {
    first,
    second,
    shift,
    bitdepth_max,
  }: TransformSettings,
  coeff: &[[i32; H]; W],
  tmp: &mut [[i32; W]; H],
) -> Rav1dResult {
  const {
    assert!(W.is_multiple_of(4));
    assert!(H.is_multiple_of(4));
  }

  let is_rect2 = W * 2 == H || H * 2 == W;
  let rnd: i32 = ::core::primitive::i32::wrapping_shr(1 << shift, 1_u32);

  let row_clip_min = vdupq_n_s32(::core::primitive::i32::wrapping_shl((!bitdepth_max), 7_u32));
  let row_clip_max = vdupq_n_s32(!::core::primitive::i32::wrapping_shl(
    (!bitdepth_max),
    7_u32,
  ));
  let col_clip_min = vdupq_n_s32(::core::primitive::i32::wrapping_shl((!bitdepth_max), 5_u32));
  let col_clip_max = vdupq_n_s32(!::core::primitive::i32::wrapping_shl(
    (!bitdepth_max),
    5_u32,
  ));
  let rnd_v = vdupq_n_s32(rnd);
  let shr = vdupq_n_s32(::core::primitive::i32::wrapping_neg(
    ::core::primitive::u32::cast_signed(shift),
  ));

  let (row_groups, _) = tmp.as_chunks_mut::<4>();

  for (group, rows) in row_groups.iter_mut().enumerate() {
    let mut v = [vdupq_n_s32(0); W];

    for (v_element, column) in v.iter_mut().zip(coeff) {
      let a = column
        .as_chunks::<4>()
        .0
        .get(group)
        .ok_or(Rav1dError::EINVAL)?;
      let t = aarch64::vld1q_s32(a);
      *v_element = match ::core::primitive::bool::then_some(is_rect2, ()) {
        ::core::option::Option::Some(()) => m181(t),
        ::core::option::Option::None => t,
      };
    }

    apply1d::<W>(first, &mut v, row_clip_min, row_clip_max);

    for e in v.iter_mut() {
      *e = clip4(
        vshlq_s32(vaddq_s32(*e, rnd_v), shr),
        col_clip_min,
        col_clip_max,
      );
    }

    for (index, values) in v.as_chunks::<4>().0.iter().enumerate() {
      let transposed = transpose4x4(*values);

      for (row, value) in rows.iter_mut().zip(transposed) {
        let slot = row
          .as_chunks_mut::<4>()
          .0
          .get_mut(index)
          .ok_or(Rav1dError::EINVAL)?;
        aarch64::vst1q_s32(slot, value);
      }
    }
  }

  for group in 0..W.div_euclid(4) {
    let mut u = [vdupq_n_s32(0); H];

    for (value, row) in u.iter_mut().zip(tmp.iter()) {
      let a = row
        .as_chunks::<4>()
        .0
        .get(group)
        .ok_or(Rav1dError::EINVAL)?;
      *value = aarch64::vld1q_s32(a);
    }

    apply1d::<H>(second, &mut u, col_clip_min, col_clip_max);

    for (value, row) in u.iter().zip(tmp.iter_mut()) {
      let slot = row
        .as_chunks_mut::<4>()
        .0
        .get_mut(group)
        .ok_or(Rav1dError::EINVAL)?;
      aarch64::vst1q_s32(slot, *value);
    }
  }

  Ok(())
}
