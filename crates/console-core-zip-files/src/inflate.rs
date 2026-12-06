//! Compatibility entry point for the shared DEFLATE codec.

use alloc::vec::Vec;

use crate::{MAX_ENTRY_BYTES, ZipError};

pub fn inflate(packed: &[u8], size: u32) -> Result<Vec<u8>, ZipError> {
  let budget = size.min(MAX_ENTRY_BYTES);
  (budget == size).then_some(()).ok_or(ZipError::TooLarge)?;

  console_core_deflate::inflate(packed, budget).map_err(ZipError::from)
}
