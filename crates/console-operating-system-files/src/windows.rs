//! Read a Windows file from a fixed offset, advancing the offset after a short read.

use console_core_arithmetic::WithinLimitsAdd;
use std::fs::File;
use std::io::{self, Read};

pub(super) fn read_exact_at(file: &File, offset: u64, into: &mut [u8]) -> io::Result<()> {
  Positioned { file, offset }.read_exact(into)
}

struct Positioned<'a> {
  file: &'a File,
  offset: u64,
}

impl Read for Positioned<'_> {
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    allow(
      explicit051_no_machine_width,
      reason = "std::io::Read requires a usize byte count; the file offset is held as u64"
    )
  )]
  fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
    let count = std::os::windows::fs::FileExt::seek_read(self.file, into, self.offset)?;
    let wide =
      u64::try_from(count).map_err(|_too_wide| io::Error::from(io::ErrorKind::InvalidInput))?;

    self.offset = self.offset.within_limits_add(wide);

    Ok(count)
  }
}
