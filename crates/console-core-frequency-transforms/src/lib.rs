//! The inverse modified discrete cosine transform for blocks of decoded audio.
//!
//! AAC and Vorbis share it while each decoder owns its block sequencing,
//! scaling, and overlap state. A transform is made once for a size, holds the
//! buffers it works in, and is asked again for every block, so asking
//! allocates nothing. It is a complex FFT of half the size with a twiddle
//! before and after, and the FFT is radix-2 over unrolled kernels for the
//! smallest sizes, which is why it stays private: nothing asks for one on its
//! own.
//!
//! The scalar transform is the only one. The SIMD one this began with was
//! behind features nothing here turned on, and `rustfft` with it.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod complex;
mod fft;
pub mod mdct;

use core::fmt;

pub use mdct::Imdct;

#[doc = "Functions needed only while building the transform tables. Angles are in radians."]
pub struct TransformMath {
  pub sine: fn(f64) -> f64,
  pub cosine: fn(f64) -> f64,
  pub square_root: fn(f64) -> f64,
}

enum TransformSize {
  Supported,
  Unsupported,
}

impl From<bool> for TransformSize {
  fn from(supported: bool) -> Self {
    match supported {
      true => Self::Supported,
      false => Self::Unsupported,
    }
  }
}

enum BufferLength {
  Exact,
  Mismatched,
}

impl From<bool> for BufferLength {
  fn from(exact: bool) -> Self {
    match exact {
      true => Self::Exact,
      false => Self::Mismatched,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformError {
  Size,
  Spectrum,
  Output,
}

impl fmt::Display for TransformError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      TransformError::Size => write!(f, "there is no transform of that size"),
      TransformError::Spectrum => write!(f, "the spectrum is not as long as the transform"),
      TransformError::Output => write!(f, "the output is not twice as long as the spectrum"),
    }
  }
}

impl core::error::Error for TransformError {}
