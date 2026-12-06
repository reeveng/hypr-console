//! Authority to resolve event nodes relative to an already-open input directory.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::{Dir, Mode, OFlags, ResolveFlags, open, openat2};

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

pub(crate) enum ReadMode {
  Blocking,
  Nonblocking,
}

impl InputDirectory {
  pub(crate) fn grant() -> io::Result<Self> {
    Self::at(Path::new(INPUT))
  }

  pub(crate) fn at(path: &Path) -> io::Result<Self> {
    let directory = open(
      path,
      OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
      Mode::empty(),
    )?;

    Ok(Self(directory))
  }

  pub(crate) fn nodes(&self) -> io::Result<Vec<NodeName>> {
    let directory = Dir::read_from(&self.0)?;

    Ok(
      directory
        .flatten()
        .filter_map(|entry| {
          let bytes = entry.file_name().to_bytes();
          bytes
            .starts_with(NODE)
            .then(|| NodeName(OsStr::from_bytes(bytes).to_owned()))
        })
        .collect(),
    )
  }

  pub(crate) fn read_node(&self, name: &OsStr, mode: ReadMode) -> io::Result<File> {
    let read_mode = match mode {
      ReadMode::Blocking => OFlags::empty(),
      ReadMode::Nonblocking => OFlags::NONBLOCK,
    };
    let file = openat2(
      &self.0,
      name,
      OFlags::RDONLY | OFlags::CLOEXEC | read_mode,
      Mode::empty(),
      ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )?;

    Ok(File::from(file))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use rustix::io::Errno;

  fn empty_file(at: &Path) -> io::Result<()> {
    let _created = open(
      at,
      OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC,
      Mode::RUSR | Mode::WUSR,
    )?;

    Ok(())
  }

  #[test]
  fn the_kernel_refuses_to_resolve_a_node_outside_the_input_grant() -> io::Result<()> {
    let base = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("console-input-grant"),
    )
    .map_err(io::Error::other)?;
    let inside = base.join("input");
    let outside = base.join("outside");
    std::fs::create_dir(&inside)?;
    empty_file(&inside.join("event0"))?;
    empty_file(&outside)?;
    std::os::unix::fs::symlink(&outside, inside.join("event1"))?;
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
}
