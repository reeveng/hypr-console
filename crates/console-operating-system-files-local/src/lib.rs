//! Select the reader, directory policy and optional descriptor transactions
//! for this Cargo target. Build tools and atomic writes can use this layer
//! without depending on the full operating-system facade.
#![forbid(unsafe_code)]

mod standard;
use console_core_never::Never;
pub use console_operating_system_files::MetadataStamp;
use console_operating_system_files::{Effect, ReadFailure};
pub use standard::{
  metadata, open_read_only, path_metadata, read_directory, remove_empty_directory,
};
use std::fs::{DirBuilder, File, Metadata};
use std::io;

cfg_select! {
  unix => {
    use console_operating_system_unix_files::{Positioned, UnixFiles};
    const PROVIDER: UnixFiles = UnixFiles;
  }
  windows => {
    use console_operating_system_windows_files::{Positioned, WindowsFiles};
    const PROVIDER: WindowsFiles = WindowsFiles;
  }
  _ => {
    mod fallback;
    use fallback::{Positioned, Provider};
    const PROVIDER: Provider = Provider;
  }
}

pub fn metadata_stamp(metadata: &Metadata) -> Result<Option<MetadataStamp>, Never> {
  let mut provider = PROVIDER;
  console_operating_system_files::metadata_stamp(metadata).run(&mut provider)
}

pub fn read_exact_at(file: &File, offset: u64, into: &mut [u8]) -> io::Result<()> {
  console_operating_system_files::read_exact_at(offset, into)
    .run(&mut Positioned(file))
    .map_err(|failure| match failure {
      ReadFailure::Source(fault) => fault,
      ReadFailure::UnexpectedEof => io::Error::from(io::ErrorKind::UnexpectedEof),
      ReadFailure::InvalidCount => io::Error::from(io::ErrorKind::InvalidData),
      ReadFailure::OffsetOverflow => io::Error::from(io::ErrorKind::InvalidInput),
      ReadFailure::Endless(endless) => io::Error::other(endless),
    })
}

pub fn write_all_at(file: &File, offset: u64, bytes: &[u8]) -> io::Result<()> {
  console_operating_system_files::write_all_at(offset, bytes).run(&mut Positioned(file))
}

pub fn private_directory_builder() -> Result<DirBuilder, Never> {
  let mut provider = PROVIDER;
  console_operating_system_files::private_directory_builder().run(&mut provider)
}

#[cfg(all(unix, feature = "transactions"))]
pub use console_operating_system_unix_files::listing;

#[cfg(all(unix, feature = "transactions"))]
pub mod transactions {
  pub use console_operating_system_unix_files::transactions::{
    DescriptorMetadata, EntryKind, Ownership, PathAccess, PathFailure, descriptor_metadata,
    metadata_at, open_directory_at_no_follow, open_directory_no_follow, open_nonblocking_read,
    open_nonblocking_read_at, open_nonblocking_read_write, open_read_write,
    open_read_write_at_no_follow, open_read_write_no_follow, open_readable_directory,
    open_user_lock_file, read_directory_descriptor, real_user_id, require_private_directory,
    symbolic_link,
  };

  #[cfg(target_os = "linux")]
  pub use console_operating_system_linux_files::transactions::{
    Device, DeviceAccess, DeviceKind, EntryIdentity, ReadMode, clone_extents, copy_range,
    copy_range_at, descriptor_path, device, entry_identity, open_beneath_without_links,
    open_path_child, open_path_descriptor, open_path_directory, open_read_only_beneath,
    path_access, remove_if_same_entry, stage_thread,
  };
  #[cfg(not(target_os = "linux"))]
  pub use console_operating_system_unix_files::transactions::portable::{
    copy_range, copy_range_at, descriptor_path, path_access, stage_thread,
  };

  #[cfg(target_vendor = "apple")]
  pub use console_operating_system_macos_files::sync_file;
  #[cfg(not(target_vendor = "apple"))]
  pub use console_operating_system_unix_files::transactions::sync_file;
}
