//! Hosts without a positioned read use the shared file cursor. Seek again
//! for every outstanding suffix, including after an interruption.
use console_core_never::Never;
use console_operating_system_files::{FileOptions, ReadAt, ReadProgress};
use std::fs::{DirBuilder, File};
use std::io;

pub(super) struct Provider;

impl FileOptions for Provider {
  type Metadata = std::fs::Metadata;
  type DirectoryBuilder = DirBuilder;

  fn private_directory_builder(&self) -> Result<DirBuilder, Never> {
    Ok(DirBuilder::new())
  }
}

pub(super) struct Positioned<'file>(pub(super) &'file File);

impl console_operating_system_files::WriteAt for Positioned<'_> {
  type Error = io::Error;

  fn write_all_at(&mut self, _offset: u64, _bytes: &[u8]) -> io::Result<()> {
    // Seeking before a write would move the shared cursor.
    Err(io::ErrorKind::Unsupported.into())
  }
}

impl ReadAt for Positioned<'_> {
  type Error = io::Error;

  fn read_at(&mut self, offset: u64, into: &mut [u8]) -> io::Result<ReadProgress> {
    use std::io::{Read, Seek, SeekFrom};
    self.0.seek(SeekFrom::Start(offset))?;
    match self.0.read(into) {
      Ok(count) => {
        let Ok(bytes) = console_core_number_conversion::fixed_index(count);

        Ok(ReadProgress::Bytes(bytes))
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::Interrupted) {
        std::cmp::Ordering::Equal => Ok(ReadProgress::Interrupted),
        std::cmp::Ordering::Greater | std::cmp::Ordering::Less => Err(fault),
      },
    }
  }
}
