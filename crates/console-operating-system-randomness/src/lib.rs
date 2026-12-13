//! Supply entropy from the local operating system.

use std::io;

#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;

pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
  cfg_select! {
    any(target_os = "linux", target_os = "android") => linux::fill(bytes),
    _ => {
      let _ = bytes;
      Err(io::ErrorKind::Unsupported.into())
    }
  }
}
