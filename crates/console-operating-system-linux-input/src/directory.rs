//! Authority to resolve event nodes relative to an already-open input directory.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub(crate) use console_operating_system_files_local::transactions::ReadMode;
use console_operating_system_files_local::transactions::{
  open_directory_no_follow, open_read_only_beneath, read_directory_descriptor,
};

use crate::device::{INPUT, NODE};

pub(crate) struct InputDirectory(OwnedFd);

#[derive(Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct NodeName(OsString);

impl AsRef<OsStr> for NodeName {
  fn as_ref(&self) -> &OsStr {
    &self.0
  }
}

impl AsRef<Path> for NodeName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

impl InputDirectory {
  pub(crate) fn grant() -> io::Result<Self> {
    Self::at(Path::new(INPUT))
  }

  pub(crate) fn at(path: &Path) -> io::Result<Self> {
    let directory = open_directory_no_follow(path)?;

    Ok(Self(directory))
  }

  pub(crate) fn nodes(&self) -> io::Result<Vec<NodeName>> {
    let directory = read_directory_descriptor(&self.0)?;

    Ok(
      directory
        .flatten()
        .flat_map(|entry| {
          let bytes = entry.file_name().to_bytes();
          bytes
            .starts_with(NODE)
            .then(|| NodeName(OsStr::from_bytes(bytes).to_owned()))
        })
        .collect(),
    )
  }

  pub(crate) fn read_node(&self, name: &OsStr, mode: ReadMode) -> io::Result<File> {
    open_read_only_beneath(&self.0, Path::new(name), mode).map_err(io::Error::from)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_atomic_writes::{LocalFiles, whole_without_overwriting};
  use console_core_temporary_directories::{LocalTemporaryDirectories, create_private, private};
  use console_operating_system_files_local::transactions::symbolic_link;
  use rustix::io::Errno;

  fn empty_file(at: &Path) -> io::Result<()> {
    LocalFiles::run(whole_without_overwriting(at, b"")).map_err(io::Error::other)
  }

  #[test]
  fn the_kernel_refuses_to_resolve_a_node_outside_the_input_grant() -> io::Result<()> {
    let inside = prepare_inside()?;
    let grant = InputDirectory::at(&inside)?;

    let _inside_node = grant.read_node(OsStr::new("event0"), ReadMode::Blocking)?;
    let link = grant.read_node(OsStr::new("event1"), ReadMode::Blocking);
    assert!(
      matches!(link, Err(fault) if fault.raw_os_error() == Some(Errno::LOOP.raw_os_error()))
    );
    let traversal = grant.read_node(OsStr::new("../outside"), ReadMode::Blocking);
    assert!(
      matches!(traversal, Err(fault) if fault.raw_os_error() == Some(Errno::XDEV.raw_os_error()))
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_inside() -> io::Result<std::path::PathBuf> {
    let base =
      LocalTemporaryDirectories::run(private("console-input-grant")).map_err(io::Error::other)?;
    let inside = base.join("input");
    let outside = base.join("outside");
    LocalTemporaryDirectories::run(create_private(&inside))?;
    empty_file(&inside.join("event0"))?;
    empty_file(&outside)?;
    symbolic_link(&outside, &inside.join("event1"))?;
    Ok(inside)
  }
}
