//! Descriptor operations with the same contract across Unix hosts.
use console_core_never::Never;
use rustix::fd::OwnedFd;
use rustix::fs::{Mode, OFlags};
use rustix::io::{self, Errno};
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd};
use std::path::Path;

pub fn descriptor_metadata(descriptor: &impl AsFd) -> io::Result<rustix::fs::Stat> {
  rustix::fs::fstat(descriptor)
}

pub fn metadata_at(directory: impl AsFd, at: &Path) -> io::Result<rustix::fs::Stat> {
  rustix::fs::statat(directory, at, rustix::fs::AtFlags::empty())
}

pub fn open_readable_directory(at: &Path) -> io::Result<OwnedFd> {
  let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;

  rustix::fs::open(at, flags, Mode::empty())
}

const DIRECTORY_NOFOLLOW: OFlags = OFlags::RDONLY
  .union(OFlags::DIRECTORY)
  .union(OFlags::NOFOLLOW);

pub fn open_directory_no_follow(at: &Path) -> io::Result<OwnedFd> {
  rustix::fs::open(at, DIRECTORY_NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
}

pub fn open_directory_at_no_follow(parent: impl AsFd, at: &Path) -> io::Result<OwnedFd> {
  rustix::fs::openat(
    parent,
    at,
    DIRECTORY_NOFOLLOW | OFlags::CLOEXEC,
    Mode::empty(),
  )
}

pub fn read_directory_descriptor(directory: impl AsFd) -> io::Result<rustix::fs::Dir> {
  rustix::fs::Dir::read_from(directory)
}

pub fn open_nonblocking_read_write(at: &Path) -> io::Result<File> {
  let flags = OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC;
  let descriptor = rustix::fs::open(at, flags, Mode::empty())?;

  Ok(File::from(descriptor))
}

pub fn open_read_write(at: &Path) -> io::Result<File> {
  let descriptor = rustix::fs::open(at, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?;

  Ok(File::from(descriptor))
}

const NONBLOCKING_READ: OFlags = OFlags::RDONLY.union(OFlags::NONBLOCK);

pub fn open_nonblocking_read(at: &Path) -> io::Result<File> {
  let descriptor = rustix::fs::open(at, NONBLOCKING_READ | OFlags::CLOEXEC, Mode::empty())?;
  Ok(File::from(descriptor))
}

pub fn open_nonblocking_read_at(parent: impl AsFd, at: &Path) -> io::Result<File> {
  let flags = NONBLOCKING_READ | OFlags::NOFOLLOW | OFlags::CLOEXEC;
  let descriptor = rustix::fs::openat(parent, at, flags, Mode::empty())?;
  Ok(File::from(descriptor))
}

pub fn open_read_write_at_no_follow(parent: impl AsFd, at: &Path) -> io::Result<File> {
  let flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC;
  let descriptor = rustix::fs::openat(parent, at, flags, Mode::empty())?;

  Ok(File::from(descriptor))
}

pub fn open_user_lock_file(at: &Path) -> io::Result<File> {
  let flags = OFlags::CREATE | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
  let mode = Mode::RUSR | Mode::WUSR;
  let descriptor = rustix::fs::open(at, flags, mode)?;
  Ok(File::from(descriptor))
}

pub use console_operating_system_files::PathAccess;

pub fn symbolic_link(from: &Path, to: &Path) -> std::io::Result<()> {
  std::os::unix::fs::symlink(from, to)
}

pub struct Ownership {
  pub user: u32,
  pub group: u32,
}

pub fn open_append(
  access: PathAccess,
  path: &Path,
  flags: OFlags,
  mode: Mode,
  scoped: impl FnOnce(&Path, OFlags, Mode) -> std::io::Result<OwnedFd>,
) -> std::io::Result<File> {
  let creation = flags | OFlags::CLOEXEC;
  let descriptor = match access {
    PathAccess::Scoped => scoped(path, creation, mode)?,
    PathAccess::Ordinary => rustix::fs::open(path, creation, mode)?,
  };

  Ok(File::from(descriptor))
}

pub fn open_pipe_writer(
  path: &Path,
  open_scoped: impl FnOnce(&Path, OFlags, Mode) -> std::io::Result<OwnedFd>,
) -> std::io::Result<File> {
  use rustix::fs::{FileType, fstat};

  let descriptor = open_scoped(path, OFlags::WRONLY, Mode::empty())?;
  let info = fstat(&descriptor)?;

  match FileType::from_raw_mode(info.st_mode) {
    FileType::Fifo => Ok(File::from(descriptor)),
    FileType::RegularFile
    | FileType::Directory
    | FileType::Symlink
    | FileType::Socket
    | FileType::CharacterDevice
    | FileType::BlockDevice
    | FileType::Unknown => Err(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      "expected a named pipe",
    )),
  }
}

pub fn real_user_id() -> Result<u32, Never> {
  Ok(rustix::process::getuid().as_raw())
}

pub enum EntryKind {
  Regular,
  Other,
}

impl From<rustix::fs::RawMode> for EntryKind {
  fn from(mode: rustix::fs::RawMode) -> Self {
    use rustix::fs::FileType;

    match FileType::from_raw_mode(mode) {
      FileType::RegularFile => Self::Regular,
      FileType::Directory
      | FileType::Symlink
      | FileType::Fifo
      | FileType::Socket
      | FileType::CharacterDevice
      | FileType::BlockDevice
      | FileType::Unknown => Self::Other,
    }
  }
}

pub enum PathFailure {
  Missing,
  NotAFile,
  SymlinkLoop,
  Other,
}

impl From<&std::io::Error> for PathFailure {
  fn from(error: &std::io::Error) -> Self {
    match Errno::from_io_error(error) {
      Some(Errno::NOENT) => Self::Missing,
      Some(Errno::LOOP) => Self::SymlinkLoop,
      Some(Errno::ISDIR | Errno::INVAL | Errno::NOTDIR) => Self::NotAFile,
      Some(_) | None => Self::Other,
    }
  }
}

pub fn sync_file(file: &File) -> io::Result<()> {
  rustix::fs::fsync(file)
}

pub mod portable {
  use super::*;

  pub fn open_directory(
    path: &Path,
    _directory_flags: OFlags,
    walk_directory: impl FnOnce(&Path, OFlags) -> Result<OwnedFd, Errno>,
  ) -> Result<OwnedFd, Errno> {
    walk_directory(path, OFlags::empty())
  }

  #[cfg(not(target_os = "linux"))]
  pub fn stage_thread() -> Result<u64, Never> {
    Ok(std::thread::current().id().as_u64().get())
  }

  pub fn path_access() -> Result<PathAccess, Never> {
    Ok(PathAccess::Ordinary)
  }

  pub fn path_descriptor_flags() -> std::io::Result<OFlags> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
  }

  pub fn descriptor_path(_descriptor: &impl AsRawFd) -> std::io::Result<std::path::PathBuf> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
  }

  pub fn copy_range(
    _range: std::ops::Range<u64>,
    _files: (std::os::fd::BorrowedFd<'_>, std::os::fd::BorrowedFd<'_>),
  ) -> std::io::Result<u64> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
  }

  pub fn copy_range_at(
    _range: std::ops::Range<u64>,
    _target: u64,
    _files: (std::os::fd::BorrowedFd<'_>, std::os::fd::BorrowedFd<'_>),
  ) -> std::io::Result<u64> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
  }
}
