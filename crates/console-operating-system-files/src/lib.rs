//! Operations on local files and directories needed by portable readers.

#![forbid(unsafe_code)]

use std::fs::{DirBuilder, File, Metadata, ReadDir};
use std::io;
use std::path::Path;

use console_core_never::Never;

#[cfg(all(unix, feature = "transactions"))]
pub mod transactions;

pub fn metadata(file: &File) -> io::Result<Metadata> {
  file.metadata()
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "this portable filesystem provider observes paths for program discovery and host builds"
  )
)]
pub fn path_metadata(at: &Path) -> io::Result<Metadata> {
  std::fs::metadata(at)
}

pub struct MetadataStamp {
  pub device: u64,
  pub inode: u64,
  pub bytes: u64,
  pub modified: (i64, i64),
  pub changed: (i64, i64),
}

pub fn metadata_stamp(metadata: &Metadata) -> Result<Option<MetadataStamp>, Never> {
  cfg_select! {
    unix => {
      use std::os::unix::fs::MetadataExt;

      Ok(Some(MetadataStamp {
        device: metadata.dev(),
        inode: metadata.ino(),
        bytes: metadata.len(),
        modified: (metadata.mtime(), metadata.mtime_nsec()),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
      }))
    }
    _ => {
      let _ = metadata;
      Ok(None)
    }
  }
}

pub fn open_read_only(at: &Path) -> io::Result<File> {
  File::open(at)
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the portable filesystem provider owns direct directory listing for callers below the atomic write boundary"
  )
)]
pub fn read_directory(at: &Path) -> io::Result<ReadDir> {
  std::fs::read_dir(at)
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the portable filesystem provider removes an empty directory without imposing the atomic write boundary"
  )
)]
pub fn remove_empty_directory(at: &Path) -> io::Result<()> {
  std::fs::remove_dir(at)
}

pub fn private_directory_builder() -> Result<DirBuilder, Never> {
  cfg_select! {
    unix => {
      use std::os::unix::fs::DirBuilderExt;

      let mut builder = DirBuilder::new();
      let _configured = builder.mode(0o700);
      Ok(builder)
    }
    _ => Ok(DirBuilder::new()),
  }
}

pub fn read_exact_at(file: &File, offset: u64, into: &mut [u8]) -> io::Result<()> {
  cfg_select! {
    unix => std::os::unix::fs::FileExt::read_exact_at(file, into, offset),
    windows => windows::read_exact_at(file, offset, into),
    _ => {
      use std::io::{Read, Seek, SeekFrom};

      let mut file = file;
      file.seek(SeekFrom::Start(offset))?;
      file.read_exact(into)
    }
  }
}

#[cfg(windows)]
mod windows;

#[cfg(all(unix, feature = "transactions"))]
pub mod listing;
