//! Native descriptors are opened only through the host's filesystem provider.

pub use console_core_filesystem_contract::{LinkResolution, NonblockingFiles};
use console_core_state_machine::portable::Effect;
use std::fs::File;
use std::io;
use std::path::Path;

use crate::PlatformError;
pub use console_core_bounded_reads::ReadError;

#[doc = "Read at most the specified payload size, plus one byte to detect overflow."]
#[must_use = "run the effect on a descriptor with a bounded lifetime"]
pub fn read_bytes<R: io::Read + ?Sized>(
  limit: u32,
) -> impl Effect<Vec<u8>, PlatformError<ReadError>, R> {
  console_core_bounded_reads::bytes(limit)
    .map_error(|source| PlatformError::from(("FileSystem", "read_bytes", source)))
}

#[doc = "Preserve the size limit or the UTF-8 failure and its original bytes."]
#[must_use = "run the effect on a descriptor with a bounded lifetime"]
pub fn read_text<R: io::Read + ?Sized>(
  limit: u32,
) -> impl Effect<String, PlatformError<ReadError>, R> {
  console_core_bounded_reads::text(limit)
    .map_error(|source| PlatformError::from(("FileSystem", "read_text", source)))
}

#[must_use = "run the effect to request a nonblocking file descriptor"]
pub fn open_nonblocking_read<P: NonblockingFiles>(
  path: &Path,
  links: LinkResolution,
) -> impl Effect<File, PlatformError<io::Error>, P> {
  console_core_filesystem_contract::open_nonblocking_read(path, links)
    .map_error(|source| PlatformError::from(("FileSystem", "open_nonblocking_read", source)))
}
