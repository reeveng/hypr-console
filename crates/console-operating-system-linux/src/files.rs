//! Linux provider for reads from regular files, including procfs and sysfs.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use console_core_atomic_writes::Reader;
use rustix::fs::{FileType, Mode, OFlags, fstat, open};
use rustix::io::Errno;

pub struct RegularFiles;

const MAX_READ_BYTES: u64 = 128 * 1024 * 1024 + 1;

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
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        return Err(io::Error::from(Errno::FBIG));
      }
    }

    let descriptor = open(
      at,
      OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
      Mode::empty(),
    )?;
    let stat = fstat(&descriptor)?;

    match FileType::from_raw_mode(stat.st_mode) {
      FileType::RegularFile => {}
      FileType::Directory => return Err(io::Error::from(Errno::ISDIR)),
      FileType::Symlink
      | FileType::Fifo
      | FileType::Socket
      | FileType::CharacterDevice
      | FileType::BlockDevice
      | FileType::Unknown => return Err(io::Error::from(Errno::INVAL)),
    }

    let mut input = File::from(descriptor).take(budget);
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes)?;

    Ok(bytes)
  }
}
