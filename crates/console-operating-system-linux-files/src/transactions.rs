//! Linux descriptor operations. Resolve a scoped path below its pinned
//! directory, keep symlinks out of the walk and make new handles close on exec.
use console_core_never::Never;
use console_operating_system_files::PathAccess;
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::Path;

pub fn stage_thread() -> Result<u64, Never> {
  Ok(u64::from(
    rustix::thread::gettid().as_raw_pid().cast_unsigned(),
  ))
}

/// Identity of one directory entry, observed without following its final link.
#[derive(PartialEq, Eq)]
pub struct EntryIdentity {
  volume: u64,
  file_id: u64,
}

pub fn file_identity(file: &File) -> io::Result<EntryIdentity> {
  let entry = rustix::fs::fstat(file)?;

  Ok(EntryIdentity {
    volume: entry.st_dev,
    file_id: entry.st_ino,
  })
}

pub fn entry_identity(directory: &File, name: &std::ffi::OsStr) -> io::Result<EntryIdentity> {
  let checked = crate::selection::Name::checked(name)?;
  let entry = rustix::fs::statat(
    directory,
    checked.as_ref(),
    rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
  )?;
  Ok(EntryIdentity {
    volume: entry.st_dev,
    file_id: entry.st_ino,
  })
}

pub fn remove_if_same_entry(
  directory: &File,
  name: &std::ffi::OsStr,
  expected: &EntryIdentity,
) -> io::Result<()> {
  use rustix::fs::{AtFlags, unlinkat};

  match entry_identity(directory, name) {
    Ok(current) if &current == expected => {
      unlinkat(directory, name, AtFlags::empty()).map_err(io::Error::from)
    }
    Ok(_) => Ok(()),
    Err(fault) if fault.kind() == io::ErrorKind::NotFound => Ok(()),
    Err(fault) => Err(fault),
  }
}

pub fn open_path_descriptor(at: &Path) -> io::Result<File> {
  rustix::fs::open(at, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())
    .map(File::from)
    .map_err(io::Error::from)
}

pub fn open_path_directory(at: &Path) -> io::Result<File> {
  let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;

  rustix::fs::open(at, flags, Mode::empty())
    .map(File::from)
    .map_err(io::Error::from)
}

pub fn open_path_child(directory: &File, at: &Path) -> io::Result<File> {
  use rustix::fs::{ResolveFlags, openat, openat2};
  use std::path::Component;

  let mut components = at.components();
  let name = match (components.next(), components.next()) {
    (Some(Component::Normal(name)), None) => name,
    _ => return Err(io::Error::from(Errno::INVAL)),
  };

  let flags = OFlags::PATH | OFlags::CLOEXEC;
  let resolution = ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS;

  let opened = match openat2(directory, name, flags, Mode::empty(), resolution) {
    Ok(descriptor) => Ok(descriptor),
    Err(Errno::NOSYS) => openat(directory, name, flags | OFlags::NOFOLLOW, Mode::empty()),
    Err(fault) => Err(fault),
  };
  opened.map(File::from).map_err(io::Error::from)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
  Character,
  Other,
}

pub struct Device {
  pub kind: DeviceKind,
  pub major: u32,
  pub minor: u32,
}

pub fn device(descriptor: &impl AsFd) -> io::Result<Device> {
  use rustix::fs::{FileType, fstat, major, minor};
  let stat = fstat(descriptor)?;
  let kind = match FileType::from_raw_mode(stat.st_mode) {
    FileType::CharacterDevice => DeviceKind::Character,
    FileType::RegularFile
    | FileType::Directory
    | FileType::Symlink
    | FileType::Fifo
    | FileType::Socket
    | FileType::BlockDevice
    | FileType::Unknown => DeviceKind::Other,
  };
  Ok(Device {
    kind,
    major: major(stat.st_rdev),
    minor: minor(stat.st_rdev),
  })
}

pub enum DeviceAccess {
  Console,
  NonblockingInput,
}

pub fn open_beneath_without_links(
  root: &Path,
  relative: &Path,
  access: DeviceAccess,
) -> io::Result<File> {
  use rustix::fs::{CWD, ResolveFlags, openat2};

  let access = match access {
    DeviceAccess::Console => OFlags::RDWR | OFlags::NOCTTY,
    DeviceAccess::NonblockingInput => OFlags::RDONLY | OFlags::NONBLOCK,
  };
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
  .map(File::from)
  .map_err(io::Error::from)
}

pub enum ReadMode {
  Blocking,
  Nonblocking,
}

pub fn open_read_only_beneath(directory: &File, at: &Path, mode: ReadMode) -> io::Result<File> {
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

pub fn path_access() -> Result<PathAccess, Never> {
  Ok(match rustix::process::geteuid().as_raw() {
    0 => PathAccess::Scoped,
    _user => PathAccess::Ordinary,
  })
}

#[cfg_attr(
  dylint_lib = "explicit090_no_raw_descriptor",
  expect(
    explicit090_no_raw_descriptor,
    reason = "the descriptor number is used to format a procfs entry while its owner is alive"
  )
)]
pub fn descriptor_path(descriptor: &impl AsRawFd) -> std::io::Result<std::path::PathBuf> {
  Ok(std::path::PathBuf::from(format!(
    "/proc/self/fd/{}",
    descriptor.as_raw_fd()
  )))
}

pub fn clone_extents(target: &File, source: &File) -> std::io::Result<()> {
  rustix::fs::ioctl_ficlone(target, source).map_err(std::io::Error::from)
}

pub fn copy_range(
  range: std::ops::Range<u64>,
  files: (std::os::fd::BorrowedFd<'_>, std::os::fd::BorrowedFd<'_>),
) -> std::io::Result<u64> {
  copy_range_at(range, 0, files)
}

pub fn copy_range_at(
  range: std::ops::Range<u64>,
  target: u64,
  (source, destination): (std::os::fd::BorrowedFd<'_>, std::os::fd::BorrowedFd<'_>),
) -> std::io::Result<u64> {
  use console_core_number_conversion::{checked_index, fixed_index};
  let length = range
    .end
    .checked_sub(range.start)
    .ok_or(std::io::ErrorKind::InvalidInput)?;
  let count = checked_index(length).map_err(|_too_wide| std::io::ErrorKind::InvalidInput)?;
  let mut from = range.start;
  let mut to = target;
  let Ok(bytes) =
    rustix::fs::copy_file_range(source, Some(&mut from), destination, Some(&mut to), count)
      .map(fixed_index)?;
  Ok(bytes)
}

#[cfg(test)]
mod range_copy {
  use super::{File, copy_range};
  use rustix::fs::{MemfdFlags, memfd_create};
  use std::io::{self, Seek, Write};
  use std::os::fd::AsFd;
  use std::os::unix::fs::FileExt;

  fn memory_file(name: &str, bytes: &[u8]) -> io::Result<File> {
    let descriptor = memfd_create(name, MemfdFlags::CLOEXEC)?;
    let mut file = File::from(descriptor);
    file.write_all(bytes)?;
    Ok(file)
  }

  #[test]
  fn positioned_copy_preserves_both_edges_and_reports_only_bytes_copied() -> io::Result<()> {
    let source = memory_file("source", b"prefix:abc")?;
    let destination = memory_file("destination", b"123456")?;
    let files = (source.as_fd(), destination.as_fd());
    let copied = super::copy_range_at(7..13, 2, files)?;
    assert_eq!(copied, 3);
    let mut bytes = [0; 6];
    destination.read_exact_at(&mut bytes, 0)?;
    assert_eq!(&bytes, b"12abc6");
    Ok(())
  }

  #[test]
  fn range_copy_reports_short_input_without_moving_either_cursor() -> io::Result<()> {
    let source = memory_file("source", b"prefix:abc")?;
    let destination = memory_file("destination", b"......")?;
    let files = (source.as_fd(), destination.as_fd());
    let copied = copy_range(7..13, files)?;
    assert_eq!(copied, 3);
    check_copy(source, destination)
  }

  fn check_copy(mut source: File, mut destination: File) -> io::Result<()> {
    let mut bytes = [0; 6];
    destination.read_exact_at(&mut bytes, 0)?;
    assert_eq!(&bytes, b"abc...");
    let input_position = source.stream_position()?;
    let output_position = destination.stream_position()?;
    assert_eq!((input_position, output_position), (10, 6));

    Ok(())
  }
}
