//! Read one directory without following links, including when entry types are unknown.

use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, Dir, DirEntry, FileType, Mode, OFlags};
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Unlisted {
  pub directory: PathBuf,

  pub fault: std::io::Error,
}

impl fmt::Display for Unlisted {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      to,
      "{} could not be listed: {}",
      self.directory.display(),
      self.fault
    )
  }
}

impl std::error::Error for Unlisted {}

pub type Entry = Result<PathBuf, Unlisted>;

pub enum Listed {
  File(PathBuf),
  Directory(PathBuf),
}

pub type Described = Result<Listed, Unlisted>;

fn listed_entry(
  entry: DirEntry,
  fd: &OwnedFd,
  directory: &Path,
) -> Result<Option<Described>, console_core_never::Never> {
  Ok(match entry.file_name().to_bytes() {
    b"." | b".." => None,
    _name => Some(describe(entry, fd, directory)),
  })
}

pub fn read_directory(directory: &Path) -> Result<Vec<Described>, Unlisted> {
  let fault_at = |fault: rustix::io::Errno| Unlisted {
    directory: directory.to_path_buf(),
    fault: std::io::Error::from(fault),
  };
  let fd = rustix::fs::open(
    directory,
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
    Mode::empty(),
  )
  .map_err(fault_at)?;
  let entries = Dir::read_from(&fd).map_err(fault_at)?;

  Ok(
    entries
      .flat_map(|entry| match entry {
        Ok(found) => {
          let Ok(visible) = listed_entry(found, &fd, directory);
          visible
        }
        Err(fault) => Some(Err(fault_at(fault))),
      })
      .collect(),
  )
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "the kernel supplies one directory entry name with no slash, and read_directory has removed dot and dot-dot"
  )
)]
fn describe(entry: DirEntry, fd: &OwnedFd, directory: &Path) -> Result<Listed, Unlisted> {
  let name = std::ffi::OsStr::from_bytes(entry.file_name().to_bytes());
  let path = directory.join(name);
  let kind = match entry.file_type() {
    FileType::Unknown => {
      let metadata =
        rustix::fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|fault| Unlisted {
          directory: directory.to_path_buf(),
          fault: std::io::Error::from(fault),
        })?;

      FileType::from_raw_mode(metadata.st_mode)
    }
    known @ (FileType::RegularFile
    | FileType::Directory
    | FileType::Symlink
    | FileType::Fifo
    | FileType::Socket
    | FileType::CharacterDevice
    | FileType::BlockDevice) => known,
  };

  Ok(match kind {
    FileType::Directory => Listed::Directory(path),
    FileType::Unknown
    | FileType::RegularFile
    | FileType::Symlink
    | FileType::Fifo
    | FileType::Socket
    | FileType::CharacterDevice
    | FileType::BlockDevice => Listed::File(path),
  })
}

