//! Binary digits, their order, positions in a stream, and counts.
//!
//! Rounding a position yields a byte position, while rounding a count yields
//! a byte count. Bit positions can align to a byte with the caller's overflow
//! policy.
//!
//! Primitive bit operations remain available in const functions at each width.
//!
//! An empty request is always satisfied, even by an empty mask.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimits;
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
    match set {
      true => Self::One,
      false => Self::Zero,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
  Included,
  Excluded,
}

impl From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitMask<T>(pub T);

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "The same const mask operation is required for each fixed integer width. Const trait calls cannot express it generically."
  )
)]
macro_rules! masks {
  ($($word:ty),+) => {$(
    impl BitMask<$word> {
      pub const fn contains(self, requested: Self) -> Result<Membership, Never> {
        Ok(match requested.0 & !self.0 {
          0 => Membership::Included,
          _ => Membership::Excluded,
        })
      }
    }
  )+};
}

masks!(u8, u16, u32, u64);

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
  pub const fn round_up_to_byte_or_last_position(self) -> Result<Self, Never> {
    let Ok(BytePosition(byte)) = self.byte_position_rounded_up();

    let Ok(position) = WithinLimits(byte).multiply(BITS_PER_BYTE);
    Ok(Self(position))
  }

  #[inline]
  pub const fn wrapping_align_to_byte(self) -> Result<Self, Never> {
    let Ok(BytePosition(byte)) = self.byte_position_rounded_up();

    Ok(Self(byte.wrapping_mul(BITS_PER_BYTE)))
  }
}

#[cfg(test)]
mod tests {
  use super::{BitMask, Membership};

  #[test]
  fn containment_requires_every_requested_bit() {
    assert_eq!(BitMask(0u8).contains(BitMask(0)), Ok(Membership::Included));
    assert_eq!(
      BitMask(0b110u16).contains(BitMask(0b011)),
      Ok(Membership::Excluded)
    );
    assert_eq!(
      BitMask(0b111u32).contains(BitMask(0b101)),
      Ok(Membership::Included)
    );
    assert_eq!(
      BitMask(0u64).contains(BitMask(::core::primitive::u64::wrapping_shl(1, 63_u32))),
      Ok(Membership::Excluded)
    );
  }
}
