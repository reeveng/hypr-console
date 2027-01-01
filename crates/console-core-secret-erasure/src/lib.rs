//! Erase the bytes a caller owns before releasing or reusing their storage.
//! Each byte of the slice is overwritten once, even after its last read.
//! Copies elsewhere and spare capacity outside the slice remain the caller's responsibility.

#![no_std]
#![deny(unsafe_code)]

use console_core_never::Never;

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "volatile writes preserve erasure after the last read of the secret"
  )
)]
pub fn erase(bytes: &mut [u8]) -> Result<(), Never> {
  for byte in bytes {
    #[expect(unsafe_code, reason = "ordinary stores to dead memory can be removed")]
    // SAFETY: the exclusive slice supplies a live, aligned, writable u8 for this store.
    unsafe {
      core::ptr::write_volatile(byte, 0);
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn erasure_is_limited_to_the_borrowed_slice() {
    let mut buffer = [1, 2, 0, 255, 3];
    let [_, middle @ .., _] = &mut buffer;
    let Ok(()) = erase(middle);
    assert_eq!(buffer, [1, 0, 0, 0, 3]);
    let Ok(()) = erase(&mut buffer);
    assert_eq!(buffer, [0; 5]);
    let Ok(()) = erase(&mut []);
  }
}
