//! Byte counts, stream positions, and byte order for multibyte values.

#![no_std]
#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct ByteCount(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct BytePosition(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteOrder {
  Big,
  Little,
}
