//! Supply entropy from the local operating system.
//! On GNU/Linux, getrandom lets glibc manage the kernel's vDSO fast path.
//! Keep each Linux request within the 256-byte small-read limit.

#![cfg(unix)]
use std::io;

type Fill = fn(&mut [u8]) -> io::Result<()>;

cfg_select! {
  all(target_os = "linux", target_env = "gnu") => {
    const FILL: Fill = |bytes| {
      bytes.chunks_mut(256).try_for_each(getrandom::fill).map_err(io::Error::from)
    };
  }
  any(target_os = "linux", target_os = "android") => {
    mod linux;
    const FILL: Fill = linux::fill;
  }
  target_vendor = "apple" => {
    mod apple;
    const FILL: Fill = apple::fill;
  }

  _ => {
    const FILL: Fill = |_| Err(io::Error::from(io::ErrorKind::Unsupported));
  }
}

pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
  FILL(bytes)
}
