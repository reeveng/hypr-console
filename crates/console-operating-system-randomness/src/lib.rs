//! Supply entropy from the local operating system.

use std::io;

use console_core_never::Never;

#[doc = "An inherited stream must stop delivering buffered values when the process changes."]
pub fn stream_owner() -> Result<u32, Never> {
  Ok(std::process::id())
}

type Fill = fn(&mut [u8]) -> io::Result<()>;

cfg_select! {
  unix => { const FILL: Fill = console_operating_system_unix_randomness::fill; }
  windows => { const FILL: Fill = console_operating_system_windows_randomness::fill; }
  _ => {
    const FILL: Fill = |_| Err(io::Error::from(io::ErrorKind::Unsupported));
  }
}

pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
  FILL(bytes)
}
