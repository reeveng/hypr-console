//! Supply entropy from the local operating system.
//! On GNU/Linux, getrandom lets glibc manage the kernel's vDSO fast path.
//! Keep each Linux request within the 256-byte small-read limit.

use std::io;

#[cfg(any(
  all(target_os = "linux", not(target_env = "gnu")),
  target_os = "android"
))]
mod linux;

pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
  cfg_select! {
    all(target_os = "linux", target_env = "gnu") => {
      bytes.chunks_mut(256).try_for_each(getrandom::fill).map_err(io::Error::from)
    }
    any(target_os = "linux", target_os = "android") => linux::fill(bytes),
    target_vendor = "apple" => apple(bytes),
    windows => windows(bytes),
    _ => {
      let _ = bytes;
      Err(io::ErrorKind::Unsupported.into())
    }
  }
}

#[cfg(target_vendor = "apple")]
fn apple(bytes: &mut [u8]) -> io::Result<()> {
  unsafe extern "C" {
    fn CCRandomGenerateBytes(buffer: *mut u8, length: usize) -> i32;
  }

  // SAFETY: libSystem writes at most the length of this exclusive slice.
  let status = unsafe { CCRandomGenerateBytes(bytes.as_mut_ptr(), bytes.len()) };
  match status {
    0 => Ok(()),
    _ => Err(io::Error::other(format!(
      "CCRandomGenerateBytes failed ({status})"
    ))),
  }
}

#[cfg(windows)]
fn windows(bytes: &mut [u8]) -> io::Result<()> {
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
