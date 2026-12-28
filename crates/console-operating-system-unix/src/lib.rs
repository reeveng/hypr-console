//! Unix adapters for operating-system-independent file effects.

#![cfg(unix)]
#![forbid(unsafe_code)]

use std::fs::File;
use std::io;
use std::path::Path;

use console_core_filesystem_contract::{Effect, LinkResolution, NonblockingFiles};
use rustix::fs::{Mode, OFlags, open};

pub mod file_paths;
mod regular_files;
pub mod unix_datagram;

pub use regular_files::RegularFiles;

pub struct LocalFileDescriptors;

impl LocalFileDescriptors {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl NonblockingFiles for LocalFileDescriptors {
  fn open_nonblocking_read(&mut self, at: &Path, links: LinkResolution) -> io::Result<File> {
    let read = OFlags::RDONLY | OFlags::NONBLOCK;
    let flags = match links {
      LinkResolution::Follow => read,
      LinkResolution::RefuseFinalLink => read | OFlags::NOFOLLOW,
    };
    let descriptor = open(at, flags | OFlags::CLOEXEC, Mode::empty())?;

    Ok(File::from(descriptor))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::{LocalFiles, filesystem, run_shared};
  use console_core_filesystem_contract::open_nonblocking_read;
  use console_core_temporary_directories::{LocalTemporaryDirectories, fresh};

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

  #[cfg(test)]
  fn prepare_file(
    target: &std::path::PathBuf,
    link: &std::path::PathBuf,
  ) -> Result<File, Box<dyn std::error::Error>> {
    LocalFiles::run(console_core_atomic_writes::whole(target, b"content"))?;
    LocalFiles::run(filesystem::symbolic_link(target, link))?;

    let file = LocalFileDescriptors::run(open_nonblocking_read(link, LinkResolution::Follow))?;
    Ok(file)
  }
}

pub mod files {
  pub use console_operating_system_unix_files::*;
}
