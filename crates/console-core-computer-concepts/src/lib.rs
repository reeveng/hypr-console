//! Shared types for binary values, counts, positions, and ordering.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_computer_concepts_bit::{
  Bit, BitCount, BitMask, BitOrder, BitPosition, Membership,
};
pub use console_core_computer_concepts_byte::{ByteCount, ByteOrder, BytePosition};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Equality {
  Equal,
  Unequal,
}

impl From<bool> for Equality {
  fn from(equal: bool) -> Self {
    match equal {
      true => Self::Equal,
      false => Self::Unequal,
    }
  }
}
