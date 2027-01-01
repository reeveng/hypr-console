//! Descriptor operations with the same contract across Unix hosts.
use console_core_never::Never;
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::Path;

pub use console_operating_system_files::{DescriptorMetadata, EntryKind};

fn describe(stat: rustix::fs::Stat) -> Result<DescriptorMetadata, Never> {
  use rustix::fs::FileType;
  let kind = match FileType::from_raw_mode(stat.st_mode) {
    FileType::RegularFile => EntryKind::Regular,
    FileType::Directory
    | FileType::Symlink
    | FileType::Fifo
    | FileType::Socket
    | FileType::CharacterDevice
    | FileType::BlockDevice
    | FileType::Unknown => EntryKind::Other,
  };
  Ok(DescriptorMetadata {
    kind,
    inode: stat.st_ino,
    size: stat.st_size,
  })
}

pub fn descriptor_metadata(descriptor: &impl AsFd) -> io::Result<DescriptorMetadata> {
  let stat = rustix::fs::fstat(descriptor)?;
  let Ok(metadata) = describe(stat);
  Ok(metadata)
}

pub fn metadata_at(directory: &File, at: &Path) -> io::Result<DescriptorMetadata> {
  let stat = rustix::fs::statat(directory, at, rustix::fs::AtFlags::empty())?;
  let Ok(metadata) = describe(stat);
  Ok(metadata)
}

pub fn open_readable_directory(at: &Path) -> io::Result<File> {
  let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;

  rustix::fs::open(at, flags, Mode::empty())
    .map(File::from)
    .map_err(io::Error::from)
}

const DIRECTORY_NOFOLLOW: OFlags = OFlags::RDONLY
  .union(OFlags::DIRECTORY)
  .union(OFlags::NOFOLLOW);

pub fn open_directory_no_follow(at: &Path) -> io::Result<File> {
  rustix::fs::open(at, DIRECTORY_NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
    .map(File::from)
    .map_err(io::Error::from)
}

pub fn open_directory_at_no_follow(parent: &File, at: &Path) -> io::Result<File> {
  rustix::fs::openat(
    parent,
    at,
    DIRECTORY_NOFOLLOW | OFlags::CLOEXEC,
    Mode::empty(),
  )
  .map(File::from)
  .map_err(io::Error::from)
}

pub fn read_directory_descriptor(
  directory: &File,
) -> io::Result<impl Iterator<Item = io::Result<std::ffi::OsString>>> {
  use std::ffi::OsStr;
  use std::os::unix::ffi::OsStrExt;

  let entries = rustix::fs::Dir::read_from(directory)?;
  Ok(entries.map(|entry| {
    let entry = entry?;
    Ok(OsStr::from_bytes(entry.file_name().to_bytes()).to_owned())
  }))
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

pub fn open_nonblocking_read_no_follow(at: &Path) -> io::Result<File> {
  open_no_follow(rustix::fs::CWD, at, NONBLOCKING_READ)
}

pub fn open_nonblocking_read_at(parent: &File, at: &Path) -> io::Result<File> {
  open_no_follow(parent, at, NONBLOCKING_READ)
}

pub fn open_read_write_no_follow(at: &Path) -> io::Result<File> {
  open_no_follow(rustix::fs::CWD, at, OFlags::RDWR)
}

pub fn open_read_write_at_no_follow(parent: &File, at: &Path) -> io::Result<File> {
  open_no_follow(parent, at, OFlags::RDWR)
}

fn open_no_follow(parent: impl AsFd, at: &Path, access: OFlags) -> io::Result<File> {
  let flags = access | OFlags::NOFOLLOW | OFlags::CLOEXEC;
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

#[doc = "Use metadata from the opened directory or inspect the entry without following a symlink."]
pub fn require_private_directory(metadata: &std::fs::Metadata) -> io::Result<()> {
  use std::os::unix::fs::MetadataExt;

  let user = rustix::process::geteuid().as_raw();
  match (
    metadata.is_dir(),
    metadata.mode() & 0o077,
    metadata.uid() == user,
  ) {
    (true, 0, true) => Ok(()),
    _ => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
  }
}

pub fn real_user_id() -> Result<u32, Never> {
  Ok(rustix::process::getuid().as_raw())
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
  let synced = cfg_select! {
    target_vendor = "apple" => { rustix::fs::fcntl_fullfsync(file) }
    _ => { rustix::fs::fsync(file) }
  };
  synced.map_err(io::Error::from)
}

pub mod portable {
  use super::*;

  #[cfg(not(target_os = "linux"))]
  pub fn stage_thread() -> Result<u64, Never> {
    Ok(std::thread::current().id().as_u64().get())
  }

  pub fn path_access() -> Result<PathAccess, Never> {
    Ok(PathAccess::Ordinary)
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
