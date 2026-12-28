//! Bounded Unix reads that verify the opened descriptor names a regular file.

use std::cmp::Ordering;
use std::io::{self, Read};
use std::path::Path;

use console_core_atomic_writes::{Reader, filesystem, run_shared};
use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
use rustix::io::Errno;

use crate::LocalFileDescriptors;

const MAX_READ_BYTES: u64 = 128 * 1024 * 1024 + 1;

pub struct RegularFiles;

impl Reader for RegularFiles {
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    allow(
      explicit057_no_unbounded_wait,
      reason = "the descriptor is opened nonblocking, must name a regular file, and the read has a byte ceiling"
    )
  )]
  fn bytes_up_to(&mut self, at: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let budget = limit.min(MAX_READ_BYTES);

    match budget.cmp(&limit) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Err(io::Error::from(Errno::FBIG)),
    }

    let file = Self::bytes_up_to_file(at)?;

    let mut input = file.take(budget);
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes)?;

    Ok(bytes)
  }
}

impl RegularFiles {
  fn bytes_up_to_file(at: &Path) -> io::Result<std::fs::File> {
    let file = LocalFileDescriptors::run(open_nonblocking_read(at, LinkResolution::Follow))?;
    let metadata = run_shared(filesystem::file_metadata(), &file)?;

    let kind = metadata.file_type();

    match (kind.is_file(), kind.is_dir()) {
      (true, _) => {}
      (false, true) => return Err(io::Error::from(Errno::ISDIR)),
      (false, false) => return Err(io::Error::from(Errno::INVAL)),
    }

    Ok(file)
  }
}
