//! Host operations used by the shared directory-descriptor transaction.

use console_core_iteration::reject::*;
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd};
use std::path::Path;

use console_core_never::Never;
use rustix::fd::OwnedFd;
use rustix::fs::{Mode, OFlags};
use rustix::io::{self, Errno};

#[cfg(target_os = "linux")]
pub fn open_directory(
  path: &Path,
  directory_flags: OFlags,
  walk_directory: impl FnOnce(&Path, OFlags) -> Result<OwnedFd, Errno>,
) -> Result<OwnedFd, Errno> {
  use rustix::fs::{CWD, ResolveFlags, openat2};

  let flags = directory_flags | OFlags::CLOEXEC;
  let resolve = ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;

  match openat2(CWD, path, flags, Mode::empty(), resolve) {
    Ok(directory) => Ok(directory),
    Err(Errno::NOSYS) => walk_directory(path, OFlags::PATH),
    Err(fault) => Err(fault),
  }
}

#[cfg(not(target_os = "linux"))]
pub fn open_directory(
  path: &Path,
  _directory_flags: OFlags,
  walk_directory: impl FnOnce(&Path, OFlags) -> Result<OwnedFd, Errno>,
) -> Result<OwnedFd, Errno> {
  walk_directory(path, OFlags::empty())
}

#[cfg(target_os = "linux")]
pub fn stage_thread() -> Result<u64, Never> {
  Ok(u64::from(
    rustix::thread::gettid().as_raw_pid().cast_unsigned(),
  ))
}

#[cfg(not(target_os = "linux"))]
pub fn stage_thread() -> Result<u64, Never> {
  use std::sync::atomic::{AtomicU64, Ordering};

  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "the counter gives each thread a distinct staging name within this process"
    )
  )]
  static NEXT_THREAD: AtomicU64 = AtomicU64::new(1);
  std::thread_local! {
    static STAGE_THREAD: u64 = NEXT_THREAD.fetch_add(1, Ordering::Relaxed);
  }

  Ok(STAGE_THREAD.with(|thread| *thread))
}

#[cfg(target_vendor = "apple")]
pub fn sync_file(file: &File) -> io::Result<()> {
  rustix::fs::fcntl_fullfsync(file)
}

#[cfg(not(target_vendor = "apple"))]
pub fn sync_file(file: &File) -> io::Result<()> {
  rustix::fs::fsync(file)
}

pub fn descriptor_metadata(descriptor: &impl AsFd) -> io::Result<rustix::fs::Stat> {
  rustix::fs::fstat(descriptor)
}

pub fn metadata_at(directory: impl AsFd, at: &Path) -> io::Result<rustix::fs::Stat> {
  rustix::fs::statat(directory, at, rustix::fs::AtFlags::empty())
}

#[cfg(target_os = "linux")]
#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the platform filesystem transaction uses the same pinned directory to compare the socket entry and unlink it"
  )
)]
pub fn remove_if_same_entry(
  directory: std::os::fd::BorrowedFd<'_>,
  name: &std::ffi::OsStr,
  bound: &rustix::fs::Stat,
) -> io::Result<()> {
  use rustix::fs::{AtFlags, statat, unlinkat};
  use std::cmp::Ordering;

  let basename = Path::new(name).file_name().reject(|leaf| *leaf != name);
  let leaf = basename.ok_or(Errno::INVAL)?;
  let current = match statat(directory, leaf, AtFlags::SYMLINK_NOFOLLOW) {
    Ok(entry) => entry,
    Err(Errno::NOENT) => return Ok(()),
    Err(fault) => return Err(fault),
  };
  let identity = (current.st_dev, current.st_ino);
  let expected = (bound.st_dev, bound.st_ino);

  match identity.cmp(&expected) {
    Ordering::Equal => unlinkat(directory, leaf, AtFlags::empty()),
    Ordering::Less | Ordering::Greater => Ok(()),
  }
}

#[cfg(target_os = "linux")]
pub fn open_path_descriptor(at: &Path) -> io::Result<OwnedFd> {
  rustix::fs::open(at, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())
}

#[cfg(target_os = "linux")]
pub fn open_path_directory(at: &Path) -> io::Result<OwnedFd> {
  let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;

  rustix::fs::open(at, flags, Mode::empty())
}

#[cfg(target_os = "linux")]
pub fn open_path_child(directory: &impl AsFd, at: &Path) -> io::Result<OwnedFd> {
  use rustix::fs::{ResolveFlags, openat, openat2};
  use std::path::Component;

  let mut components = at.components();
  let name = match (components.next(), components.next()) {
    (Some(Component::Normal(name)), None) => name,
    _ => return Err(Errno::INVAL),
  };

  let flags = OFlags::PATH | OFlags::CLOEXEC;
  let resolution = ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS;

  match openat2(directory, name, flags, Mode::empty(), resolution) {
    Ok(descriptor) => Ok(descriptor),
    Err(Errno::NOSYS) => openat(directory, name, flags | OFlags::NOFOLLOW, Mode::empty()),
    Err(fault) => Err(fault),
  }
}

#[cfg(target_os = "linux")]
pub fn open_beneath_without_links(
  root: &Path,
  relative: &Path,
  access: OFlags,
) -> io::Result<OwnedFd> {
  use rustix::fs::{CWD, ResolveFlags, openat2};

  let no_links = ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
  let directory = openat2(
    CWD,
    root,
    OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
    Mode::empty(),
    no_links,
  )?;

  openat2(
    &directory,
    relative,
    access | OFlags::CLOEXEC,
    Mode::empty(),
    no_links | ResolveFlags::BENEATH,
  )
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

#[cfg(target_os = "linux")]
pub enum ReadMode {
  Blocking,
  Nonblocking,
}

#[cfg(target_os = "linux")]
pub fn open_read_only_beneath(
  directory: impl AsFd,
  at: &Path,
  mode: ReadMode,
) -> io::Result<File> {
  use rustix::fs::{ResolveFlags, openat2};

  let wait = match mode {
    ReadMode::Blocking => OFlags::empty(),
    ReadMode::Nonblocking => OFlags::NONBLOCK,
  };
  let descriptor = openat2(
    directory,
    at,
    OFlags::RDONLY | OFlags::CLOEXEC | wait,
    Mode::empty(),
    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
  )?;

  Ok(File::from(descriptor))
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

pub fn open_nonblocking_read_at(parent: impl AsFd, at: &Path) -> io::Result<File> {
  let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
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

pub enum PathAccess {
  Scoped,
  Ordinary,
}

pub fn path_access() -> Result<PathAccess, Never> {
  cfg_select! {
    target_os = "linux" => Ok(match rustix::process::geteuid().as_raw() {
      0 => PathAccess::Scoped,
      _user => PathAccess::Ordinary,
    }),
    _ => Ok(PathAccess::Ordinary),
  }
}

pub fn symbolic_link(from: &Path, to: &Path) -> std::io::Result<()> {
  std::os::unix::fs::symlink(from, to)
}

pub struct Ownership {
  pub user: u32,
  pub group: u32,
}

pub fn set_owner(at: &Path, owner: Ownership) -> std::io::Result<()> {
  std::os::unix::fs::chown(at, Some(owner.user), Some(owner.group))
}

pub fn path_descriptor_flags() -> std::io::Result<OFlags> {
  cfg_select! {
    target_os = "linux" => Ok(OFlags::PATH),
    _ => Err(std::io::ErrorKind::Unsupported.into()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit090_no_raw_descriptor",
  expect(
    explicit090_no_raw_descriptor,
    reason = "the descriptor number is used to format a procfs entry while its owner is alive"
  )
)]
pub fn descriptor_path(descriptor: &impl AsRawFd) -> std::io::Result<std::path::PathBuf> {
  cfg_select! {
    target_os = "linux" => Ok(std::path::PathBuf::from(format!("/proc/self/fd/{}", descriptor.as_raw_fd()))),
    _ => {
      let _ = descriptor;
      Err(std::io::ErrorKind::Unsupported.into())
    }
  }
}

pub fn open_append(
  path: &Path,
  flags: OFlags,
  mode: Mode,
  scoped: impl FnOnce(&Path, OFlags, Mode) -> std::io::Result<OwnedFd>,
) -> std::io::Result<File> {
  let Ok(access) = path_access();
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

impl From<u32> for EntryKind {
  fn from(mode: u32) -> Self {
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

#[cfg(target_os = "linux")]
pub fn clone_extents(target: &File, source: &File) -> std::io::Result<()> {
  let checked_value = rustix::fs::ioctl_ficlone(target, source)?;
  Ok(checked_value)
}
