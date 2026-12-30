//! A single application-owned record. Replacement confirms durability.

#![no_std]
#![forbid(unsafe_code)]

use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
  Full,
  InvalidData,
  Unavailable,
  DurabilityUnknown,
}

impl fmt::Display for Error {
  fn fmt(&self, into: &mut fmt::Formatter<'_>) -> fmt::Result {
    into.write_str(match self {
      Self::Full => "the configuration store is full",
      Self::InvalidData => "the saved configuration is invalid",
      Self::Unavailable => "the configuration store is unavailable",
      Self::DurabilityUnknown => "the configuration replacement could not be confirmed",
    })
  }
}

impl core::error::Error for Error {}

pub trait File {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error>;

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error>;
}
