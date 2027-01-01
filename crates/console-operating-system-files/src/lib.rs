//! Portable file effects. Hosted programs use the local facade. A native
//! program supplies a storage grant and needs no paths or descriptors.
#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

mod reading;
pub use reading::{ReadAt, ReadFailure, ReadProgress, read_exact_at};

#[doc = "Scope privileged opens to the owner's directory."]
pub enum PathAccess {
  Scoped,
  Ordinary,
}

#[doc = "A reusable cache identity needs both a volume-relative file identifier"]
#[doc = "and a change stamp. Providers without these guarantees return no stamp."]
pub struct MetadataStamp {
  pub volume: u64,
  pub file_id: u64,
  pub bytes: u64,
  pub modified: (i64, i64),
  pub changed: (i64, i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
  Regular,
  Other,
}

pub struct DescriptorMetadata {
  pub kind: EntryKind,
  pub inode: u64,
  pub size: i64,
}

pub trait FileOptions {
  type Metadata;
  type DirectoryBuilder;

  fn metadata_stamp(&self, _metadata: &Self::Metadata) -> Result<Option<MetadataStamp>, Never> {
    Ok(None)
  }

  fn private_directory_builder(&self) -> Result<Self::DirectoryBuilder, Never>;
}

#[must_use = "supply the file provider to observe the cache identity"]
pub fn metadata_stamp<P: FileOptions>(
  metadata: &P::Metadata,
) -> impl Effect<Option<MetadataStamp>, Never, P> {
  move |provider: &mut P| provider.metadata_stamp(metadata)
}

#[must_use = "supply the file provider to select private directory permissions"]
pub fn private_directory_builder<P: FileOptions>() -> impl Effect<P::DirectoryBuilder, Never, P> {
  |provider: &mut P| provider.private_directory_builder()
}

#[doc = "Replace the full range without moving the shared file cursor."]
pub trait WriteAt {
  type Error;

  fn write_all_at(&mut self, offset: u64, bytes: &[u8]) -> Result<(), Self::Error>;
}

#[must_use = "supply a positioned writer to replace the requested range"]
pub fn write_all_at<P: WriteAt>(offset: u64, bytes: &[u8]) -> impl Effect<(), P::Error, P> {
  move |writer: &mut P| writer.write_all_at(offset, bytes)
}
