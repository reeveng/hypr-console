//! Binary digits, their order, positions in a stream, and counts.
//!
//! Rounding a position yields a byte position, while rounding a count yields
//! a byte count. Bit positions can align to a byte with the caller's overflow
//! policy.

#![no_std]
#![forbid(unsafe_code)]

use console_core_computer_concepts_byte::{ByteCount, BytePosition};
use console_core_never::Never;

const BITS_PER_BYTE: u64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bit {
  Zero,
  One,
}

impl From<bool> for Bit {
  #[inline]
  fn from(set: bool) -> Self {
    match bool::then_some(set, ()) {
      Some(()) => Self::One,
      None => Self::Zero,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitOrder {
  LeastSignificantFirst,
  MostSignificantFirst,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct BitCount(pub u64);

impl BitCount {
  #[inline]
  pub const fn bytes_rounded_down(self) -> Result<ByteCount, Never> {
    Ok(ByteCount(self.0.div_euclid(BITS_PER_BYTE)))
  }

  #[inline]
  pub const fn bytes_rounded_up(self) -> Result<ByteCount, Never> {
    Ok(ByteCount(self.0.div_ceil(BITS_PER_BYTE)))
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct BitPosition(pub u64);

impl BitPosition {
  #[inline]
  pub const fn byte_position_rounded_down(self) -> Result<BytePosition, Never> {
    Ok(BytePosition(self.0.div_euclid(BITS_PER_BYTE)))
  }

  #[inline]
  pub const fn byte_position_rounded_up(self) -> Result<BytePosition, Never> {
    Ok(BytePosition(self.0.div_ceil(BITS_PER_BYTE)))
  }

  #[inline]
  pub const fn bit_offset_in_byte(self) -> Result<u64, Never> {
    Ok(self.0.rem_euclid(BITS_PER_BYTE))
  }

  #[inline]
  pub const fn saturating_align_to_byte(self) -> Result<Self, Never> {
    let Ok(BytePosition(byte)) = self.byte_position_rounded_up();

    Ok(Self(byte.saturating_mul(BITS_PER_BYTE)))
  }

  #[inline]
  pub const fn wrapping_align_to_byte(self) -> Result<Self, Never> {
    let Ok(BytePosition(byte)) = self.byte_position_rounded_up();

    Ok(Self(byte.wrapping_mul(BITS_PER_BYTE)))
  }
}
