//! Window coefficients used to join neighboring blocks of decoded audio.
//!
//! Sine and Kaiser–Bessel windows are used by AAC. The Vorbis half-window is
//! also used for the low-overlap synthesis in Opus CELT. Decoders choose their
//! window sizes and retain their own block transitions and overlap state.
//!
//! Both generators are made once, when a decoder starts, and write into a slice
//! the caller owns. A slice shorter than the window is filled as far as it
//! goes rather than refused, and one longer keeps its tail untouched.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

mod window;

pub struct Window {
  pub mode: WindowType,
  pub gain: Gain,
  pub size: u32,
  pub extent: Extent,
}

pub use window::{Extent, Gain, KaiserAlpha, WindowType};

use console_core_never::Never;
use console_core_number_conversion::{Float, narrow_f32};
use core::f64::consts::FRAC_PI_2;

#[doc = "Functions used to generate window coefficients. Both sine functions take radians."]
pub struct WindowMath {
  pub sine: fn(f64) -> f64,
  pub sine_f32: fn(f32) -> f32,
  pub square_root: fn(f64) -> f64,
}

#[cfg(feature = "std")]
const STANDARD: WindowMath = WindowMath {
  sine: f64::sin,
  sine_f32: f32::sin,
  square_root: f64::sqrt,
};

#[cfg(feature = "std")]
pub fn generate_window(
  mode: WindowType,
  gain: Gain,
  size: u32,
  extent: Extent,
  dst: &mut [f32],
) -> Result<(), Never> {
  STANDARD.generate_window(
    Window {
      mode,
      gain,
      size,
      extent,
    },
    dst,
  )
}

#[cfg(feature = "std")]
pub fn vorbis_half(dst: &mut [f32]) -> Result<(), Never> {
  STANDARD.vorbis_half(dst)
}

impl WindowMath {
  pub fn vorbis_half(&self, dst: &mut [f32]) -> Result<(), Never> {
    let Ok(denominator) = dst.len().float();

    for (index, value) in dst.iter_mut().enumerate() {
      let Ok(position) = index.float();
      let angle = FRAC_PI_2 * ((position + 0.5) / denominator);
      let sine = (self.sine)(angle);
      let Ok(coefficient) = narrow_f32((self.sine)(FRAC_PI_2 * (sine * sine)));

      *value = coefficient;
    }

    Ok(())
  }
}
