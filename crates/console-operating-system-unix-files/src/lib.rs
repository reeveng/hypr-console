//! File operations shared by Unix hosts. The host chooses how to resolve
//! protected paths and which synchronization guarantee to request.
#![cfg(unix)]
#![forbid(unsafe_code)]
#![cfg_attr(
  all(feature = "transactions", not(target_os = "linux")),
  feature(thread_id_value)
)]
use console_core_never::Never;
use console_operating_system_files::ReadProgress;
use console_operating_system_files::{FileOptions, MetadataStamp};
use std::fs::{DirBuilder, File, Metadata};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt};

#[cfg(feature = "transactions")]
pub mod listing;
#[cfg(feature = "transactions")]
pub mod transactions;

pub struct UnixFiles;

pub struct Positioned<'file>(pub &'file File);

impl console_operating_system_files::ReadAt for Positioned<'_> {
  type Error = io::Error;

  fn read_at(&mut self, offset: u64, into: &mut [u8]) -> io::Result<ReadProgress> {
    match self.0.read_at(into, offset) {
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

impl FileOptions for UnixFiles {
  type Metadata = std::fs::Metadata;
  type DirectoryBuilder = DirBuilder;

  fn metadata_stamp(&self, metadata: &Metadata) -> Result<Option<MetadataStamp>, Never> {
    Ok(Some(MetadataStamp {
      volume: metadata.dev(),
      file_id: metadata.ino(),
      bytes: metadata.len(),
      modified: (metadata.mtime(), metadata.mtime_nsec()),
      changed: (metadata.ctime(), metadata.ctime_nsec()),
    }))
  }

  fn private_directory_builder(&self) -> Result<DirBuilder, Never> {
    let mut builder = DirBuilder::new();
    let _configured = builder.mode(0o700);
    Ok(builder)
  }
}

impl console_operating_system_files::WriteAt for Positioned<'_> {
  type Error = io::Error;

  fn write_all_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
    self.0.write_all_at(bytes, offset)
  }
}
