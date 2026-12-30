//! Windows reads always supply an offset, including on a retry.
#![cfg(windows)]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_operating_system_files::ReadProgress;
use console_operating_system_files::{FileOptions, ReadAt};
use std::fs::{DirBuilder, File};
use std::io;
use std::os::windows::fs::FileExt;

pub struct WindowsFiles;

impl FileOptions for WindowsFiles {
  type Metadata = std::fs::Metadata;
  type DirectoryBuilder = DirBuilder;

  fn private_directory_builder(&self) -> Result<DirBuilder, Never> {
    Ok(DirBuilder::new())
  }
}

pub struct Positioned<'file>(pub &'file File);

impl console_operating_system_files::WriteAt for Positioned<'_> {
  type Error = io::Error;

  #[doc = "Decline positioned writes because FileExt::seek_write updates the shared file cursor."]
  fn write_all_at(&mut self, _offset: u64, _bytes: &[u8]) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
  }
}

impl ReadAt for Positioned<'_> {
  type Error = io::Error;

  fn read_at(&mut self, offset: u64, into: &mut [u8]) -> io::Result<ReadProgress> {
    match self.0.seek_read(into, offset) {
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
