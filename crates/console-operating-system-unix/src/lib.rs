//! Unix adapters for operating-system-independent file effects.

#![cfg(unix)]
#![forbid(unsafe_code)]

use std::fs::File;
use std::io;
use std::path::Path;

use console_core_filesystem_contract::{Effect, LinkResolution, NonblockingFiles};
use console_operating_system_unix_files::transactions;

pub mod file_paths;
mod regular_files;
pub mod unix_datagram;

pub use regular_files::RegularFiles;

pub struct LocalFileDescriptors;

impl LocalFileDescriptors {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl NonblockingFiles for LocalFileDescriptors {
  fn open_nonblocking_read(&mut self, at: &Path, links: LinkResolution) -> io::Result<File> {
    match links {
      LinkResolution::Follow => transactions::open_nonblocking_read(at),
      LinkResolution::RefuseFinalLink => transactions::open_nonblocking_read_no_follow(at),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, run_shared};
  use console_core_filesystem_contract::open_nonblocking_read;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};

  #[test]
  fn descriptor_opens_obey_the_callers_final_link_policy()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = LocalTemporaryDirectories::run(fresh("nonblocking-files"))?;
    let target = directory.join("file");
    let link = directory.join("link");
    let file = prepare_file(&target, &link)?;
    let metadata = run_shared(filesystem::file_metadata(), &file)?;
    assert_eq!(metadata.len(), 7);

    let refused = LocalFileDescriptors::run(open_nonblocking_read(
      &link,
      LinkResolution::RefuseFinalLink,
    ));
    assert!(
      matches!(refused, Err(fault) if fault.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()))
    );

    LocalFiles::run(filesystem::remove_folder_tree(directory))?;

    Ok(())
  }

  #[test]
  fn directory_operations_preserve_names_and_report_standard_errors()
  -> Result<(), Box<dyn std::error::Error>> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use transactions::{DescriptorMetadata, EntryKind};

    let temporary = LocalTemporaryDirectories::run(console_operating_system_temporary_directories::private(
      "directory-contract",
    ))?;
    let root = LocalFiles::run(filesystem::canonicalize(&temporary))?;
    let name = OsStr::from_bytes(b"record-\xff");
    let at = root.join(name);
    LocalFiles::run(console_operating_system_atomic_writes::whole(&at, b"record"))?;

    let directory: File = transactions::open_directory_no_follow(&root)?;
    let metadata = run_shared(filesystem::file_metadata(), &directory)?;
    transactions::require_private_directory(&metadata)?;
    let names = transactions::read_directory_descriptor(&directory)?;
    let entries = names.collect::<io::Result<Vec<std::ffi::OsString>>>()?;
    assert!(entries.iter().any(|entry| entry == name));

    let relative = Path::new(name);
    let file: File = transactions::open_nonblocking_read_at(&directory, relative)?;
    let metadata = run_shared(filesystem::file_metadata(), &file)?;
    assert_eq!(
      transactions::require_private_directory(&metadata).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    let opened: DescriptorMetadata = transactions::descriptor_metadata(&file)?;
    let named = transactions::metadata_at(&directory, relative)?;
    assert_eq!(opened.kind, EntryKind::Regular);
    assert_eq!(opened.size, 6);
    assert_eq!(named.inode, opened.inode);

    LocalFiles::run(filesystem::remove_file(at))?;
    let missing: io::Result<DescriptorMetadata> = transactions::metadata_at(&directory, relative);
    assert!(matches!(missing, Err(fault) if fault.kind() == io::ErrorKind::NotFound));
    Ok(())
  }

  #[cfg(test)]
  fn prepare_file(
    target: &std::path::PathBuf,
    link: &std::path::PathBuf,
  ) -> Result<File, Box<dyn std::error::Error>> {
    LocalFiles::run(console_operating_system_atomic_writes::whole(target, b"content"))?;
    LocalFiles::run(filesystem::symbolic_link(target, link))?;

    let file = LocalFileDescriptors::run(open_nonblocking_read(link, LinkResolution::Follow))?;
    Ok(file)
  }
}

pub mod files {
  pub use console_operating_system_unix_files::*;
}
