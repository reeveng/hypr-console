//! Windows system entropy.
#![cfg(windows)]
use std::io;

pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
  #[link(name = "bcrypt")]
  unsafe extern "system" {
    fn BCryptGenRandom(
      algorithm: *mut core::ffi::c_void,
      buffer: *mut u8,
      length: u32,
      flags: u32,
    ) -> i32;
  }

  const SYSTEM_PREFERRED: u32 = 2;
  for chunk in bytes.chunks_mut(65536) {
    let length = u32::try_from(chunk.len()).map_err(io::Error::other)?;
    // SAFETY: the system provider takes a null algorithm and writes at
    // most length bytes to the exclusively borrowed chunk.
    let status = unsafe {
      BCryptGenRandom(
        core::ptr::null_mut(),
        chunk.as_mut_ptr(),
        length,
        SYSTEM_PREFERRED,
      )
    };
    match status {
      0 => {}
      _ => {
        return Err(io::Error::other(format!(
          "BCryptGenRandom failed ({status:#x})"
        )));
      }
    }
  }
  Ok(())
}
