//! AV1 unit headers and tile entropy. The frame decoder owns the input storage
//! and the probability tables adapted from the decoded symbols.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

use core::fmt;

mod arithmetic;
pub mod headers;
pub mod range;

pub use arithmetic::{inv_recenter, ulog2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntropyError {
  InvalidData,
}

impl fmt::Display for EntropyError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidData => out.write_str("invalid AV1 entropy data"),
    }
  }
}

impl core::error::Error for EntropyError {}

pub type EntropyResult<T = ()> = Result<T, EntropyError>;
