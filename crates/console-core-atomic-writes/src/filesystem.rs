//! File operations through a caller-supplied filesystem.

use std::fmt;
use std::fs::{File, FileType, Metadata, OpenOptions, Permissions, TryLockError};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use console_operating_system_files::transactions::Ownership;
use console_operating_system_files::transactions::{self, PathAccess};

use crate::{Effect, LocalFiles};

mod privileged;

pub struct ReadDir {
  path: PathBuf,
  native: std::fs::ReadDir,
}

impl Iterator for ReadDir {
  type Item = io::Result<DirectoryEntry>;

  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "DirEntry::file_name is a single basename supplied by the open directory iterator"
    )
  )]
  fn next(&mut self) -> Option<Self::Item> {
    self.native.next().map(|entry| {
      entry.map(|native| DirectoryEntry {
        path: self.path.join(native.file_name()),
        native,
      })
    })
  }
}

pub struct DirectoryEntry {
  path: PathBuf,
  native: std::fs::DirEntry,
}

impl DirectoryEntry {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this adapter preserves the standard DirEntry path accessor contract"
    )
  )]
  pub fn path(&self) -> PathBuf {
    self.path.clone()
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this adapter preserves the standard DirEntry basename accessor contract"
    )
  )]
  pub fn file_name(&self) -> std::ffi::OsString {
    self.native.file_name()
  }

  pub fn file_type(&self) -> io::Result<FileType> {
    self.native.file_type()
  }

  pub fn metadata(&self) -> io::Result<Metadata> {
    self.native.metadata()
  }
}

pub trait FileSystem {
  fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64>;

  fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  fn hard_link(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  fn symbolic_link(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  fn set_owner(&mut self, at: &Path, owner: Ownership) -> io::Result<()>;

  fn create_folders(&mut self, at: &Path) -> io::Result<()>;

  fn remove_folder_tree(&mut self, at: &Path) -> io::Result<()>;

  fn create_directory(&mut self, at: &Path) -> io::Result<()>;

  fn remove_directory(&mut self, at: &Path) -> io::Result<()>;

  fn remove_file(&mut self, at: &Path) -> io::Result<()>;

  fn metadata(&mut self, at: &Path) -> io::Result<Metadata>;

  fn link_metadata(&mut self, at: &Path) -> io::Result<Metadata>;

  fn canonicalize(&mut self, at: &Path) -> io::Result<PathBuf>;

  fn read_link(&mut self, at: &Path) -> io::Result<PathBuf>;

  fn open(&mut self, at: &Path, options: &OpenOptions) -> io::Result<File>;

  fn open_read_only(&mut self, at: &Path) -> io::Result<File> {
    self.open(at, OpenOptions::new().read(true))
  }

  fn read(&mut self, at: &Path) -> io::Result<Vec<u8>>;

  fn read_text(&mut self, at: &Path) -> io::Result<String>;

  fn read_directory(&mut self, at: &Path) -> io::Result<ReadDir>;
}

#[cfg_attr(
  dylint_lib = "explicit083_no_path_as_root",
  expect(
    explicit083_no_path_as_root,
    reason = "each path-based standard library call in this provider is behind the platform access check; scoped branches use held directory descriptors"
  )
)]
impl FileSystem for LocalFiles {
  fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::copy(from, to),
      PathAccess::Ordinary => {}
    }

    std::fs::copy(from, to)
  }

  fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::rename(from, to),
      PathAccess::Ordinary => {}
    }

    std::fs::rename(from, to)
  }

  fn hard_link(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::hard_link(from, to),
      PathAccess::Ordinary => {}
    }

    std::fs::hard_link(from, to)
  }

  fn symbolic_link(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::symbolic_link(from, to),
      PathAccess::Ordinary => {}
    }

    transactions::symbolic_link(from, to)
  }

  fn set_owner(&mut self, at: &Path, owner: Ownership) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::set_owner(at, owner),
      PathAccess::Ordinary => {}
    }

    transactions::set_owner(at, owner)
  }

  fn create_folders(&mut self, at: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::create_folders(at),
      PathAccess::Ordinary => {}
    }

    std::fs::create_dir_all(at)
  }

  fn remove_folder_tree(&mut self, at: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::remove_folder_tree(at),
      PathAccess::Ordinary => {}
    }

    std::fs::remove_dir_all(at)
  }

  fn create_directory(&mut self, at: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => {
        return privileged::create_directory(at, rustix::fs::Mode::from_raw_mode(0o755));
      }
      PathAccess::Ordinary => {}
    }

    std::fs::create_dir(at)
  }

  fn remove_directory(&mut self, at: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::remove(at, rustix::fs::AtFlags::REMOVEDIR),
      PathAccess::Ordinary => {}
    }

    std::fs::remove_dir(at)
  }

  fn remove_file(&mut self, at: &Path) -> io::Result<()> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::remove(at, rustix::fs::AtFlags::empty()),
      PathAccess::Ordinary => {}
    }

    std::fs::remove_file(at)
  }

  fn metadata(&mut self, at: &Path) -> io::Result<Metadata> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::metadata(at),
      PathAccess::Ordinary => {}
    }

    console_operating_system_files::path_metadata(at)
  }

  fn link_metadata(&mut self, at: &Path) -> io::Result<Metadata> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::link_metadata(at),
      PathAccess::Ordinary => {}
    }

    std::fs::symlink_metadata(at)
  }

  fn canonicalize(&mut self, at: &Path) -> io::Result<PathBuf> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::canonicalize(at),
      PathAccess::Ordinary => {}
    }

    std::fs::canonicalize(at)
  }

  fn read_link(&mut self, at: &Path) -> io::Result<PathBuf> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::read_link(at),
      PathAccess::Ordinary => {}
    }

    std::fs::read_link(at)
  }

  fn open(&mut self, at: &Path, options: &OpenOptions) -> io::Result<File> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => {
        return Err(io::Error::new(
          io::ErrorKind::PermissionDenied,
          "privileged opens require an explicit file operation",
        ));
      }
      PathAccess::Ordinary => {}
    }

    options.open(at)
  }

  fn open_read_only(&mut self, at: &Path) -> io::Result<File> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => return privileged::open_read_only(at),
      PathAccess::Ordinary => {}
    }

    OpenOptions::new().read(true).open(at)
  }

  fn read(&mut self, at: &Path) -> io::Result<Vec<u8>> {
    read_file(at, crate::MAX_FILE_READ_BYTES.saturating_sub(1))
  }

  fn read_text(&mut self, at: &Path) -> io::Result<String> {
    let bytes = read_file(at, u64::from(crate::MAX_TEXT_BYTES))?;

    String::from_utf8(bytes).map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))
  }

  fn read_directory(&mut self, at: &Path) -> io::Result<ReadDir> {
    let Ok(mode) = transactions::path_access();

    match mode {
      PathAccess::Scoped => {
        return privileged::read_directory(at).map(|native| ReadDir {
          path: at.to_path_buf(),
          native,
        });
      }
      PathAccess::Ordinary => {}
    }

    let native = std::fs::read_dir(at)?;
    Ok(ReadDir {
      path: at.to_path_buf(),
      native,
    })
  }
}

fn read_file(at: &Path, limit: u64) -> io::Result<Vec<u8>> {
  let descriptor = read_descriptor(at)?;
  let bytes = crate::bytes_from_descriptor(descriptor, limit.saturating_add(1))?;
  let length = u64::try_from(bytes.len()).map_err(|_too_wide| io::ErrorKind::FileTooLarge)?;

  match length.cmp(&limit) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Ok(bytes),
    std::cmp::Ordering::Greater => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
  }
}

fn read_descriptor(at: &Path) -> io::Result<std::os::fd::OwnedFd> {
  use rustix::fs::{Mode, OFlags};

  let Ok(mode) = transactions::path_access();

  match mode {
    PathAccess::Scoped => return privileged::open_read_only(at).map(Into::into),
    PathAccess::Ordinary => {}
  }

  let descriptor = rustix::fs::open(
    at,
    OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
    Mode::empty(),
  )?;
  Ok(descriptor)
}

#[must_use]
pub fn copy<Dependency: FileSystem>(
  from: impl AsRef<Path>,
  to: impl AsRef<Path>,
) -> impl Effect<u64, io::Error, Dependency> {
  move |files: &mut Dependency| files.copy(from.as_ref(), to.as_ref())
}

#[must_use]
pub fn rename<Dependency: FileSystem>(
  from: impl AsRef<Path>,
  to: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.rename(from.as_ref(), to.as_ref())
}

#[must_use]
pub fn hard_link<Dependency: FileSystem>(
  from: impl AsRef<Path>,
  to: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.hard_link(from.as_ref(), to.as_ref())
}

#[must_use]
pub fn symbolic_link<Dependency: FileSystem>(
  from: impl AsRef<Path>,
  to: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.symbolic_link(from.as_ref(), to.as_ref())
}

#[must_use]
pub fn set_owner<Dependency: FileSystem>(
  at: impl AsRef<Path>,
  owner: Ownership,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.set_owner(at.as_ref(), owner)
}

#[must_use]
pub fn create_folders<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.create_folders(at.as_ref())
}

#[must_use]
pub fn remove_folder_tree<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.remove_folder_tree(at.as_ref())
}

#[must_use]
pub fn create_directory<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.create_directory(at.as_ref())
}

#[must_use]
pub fn create_private_directory(at: &Path) -> impl Effect<(), io::Error, LocalFiles> {
  create_private(at, PrivateCreation::Leaf)
}

#[must_use]
pub fn create_private_folders(at: &Path) -> impl Effect<(), io::Error, LocalFiles> {
  create_private(at, PrivateCreation::Tree)
}

#[derive(Clone, Copy)]
enum PrivateCreation {
  Leaf,
  Tree,
}

#[cfg_attr(
  dylint_lib = "explicit083_no_path_as_root",
  expect(
    explicit083_no_path_as_root,
    reason = "PathAccess::Ordinary chooses the unprivileged builder. The privileged creation path pins a directory descriptor"
  )
)]
#[must_use]
fn create_private(
  at: &Path,
  creation: PrivateCreation,
) -> impl Effect<(), io::Error, LocalFiles> {
  move |_files: &mut LocalFiles| match (transactions::path_access(), creation) {
    (Ok(PathAccess::Scoped), PrivateCreation::Leaf) => {
      privileged::create_directory(at, rustix::fs::Mode::RWXU)
    }
    (Ok(PathAccess::Scoped), PrivateCreation::Tree) => privileged::create_private_folders(at),
    (Ok(PathAccess::Ordinary), requested) => {
      let Ok(mut builder) = console_operating_system_files::private_directory_builder();

      match requested {
        PrivateCreation::Leaf => {}
        PrivateCreation::Tree => {
          let _recursive = builder.recursive(true);
        }
      }

      builder.create(at)
    }
  }
}

#[must_use]
pub fn remove_directory<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.remove_directory(at.as_ref())
}

#[must_use]
pub fn remove_file<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.remove_file(at.as_ref())
}

#[must_use]
pub fn metadata<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<Metadata, io::Error, Dependency> {
  move |files: &mut Dependency| files.metadata(at.as_ref())
}

#[must_use]
pub fn link_metadata<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<Metadata, io::Error, Dependency> {
  move |files: &mut Dependency| files.link_metadata(at.as_ref())
}

#[must_use]
pub fn canonicalize<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<PathBuf, io::Error, Dependency> {
  move |files: &mut Dependency| files.canonicalize(at.as_ref())
}

#[must_use]
pub fn read_link<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<PathBuf, io::Error, Dependency> {
  move |files: &mut Dependency| files.read_link(at.as_ref())
}

#[must_use]
pub fn file_metadata<'file>() -> impl Effect<Metadata, io::Error, &'file File> {
  |file: &mut &'file File| console_operating_system_files::metadata(file)
}

#[must_use]
pub fn sync_file<'file>() -> impl Effect<(), io::Error, &'file File> {
  |file: &mut &'file File| file.sync_all()
}

#[must_use]
pub fn set_file_length<'file>(bytes: u64) -> impl Effect<(), io::Error, &'file File> {
  move |file: &mut &'file File| file.set_len(bytes)
}

#[must_use]
pub fn set_file_modified<'file>(when: SystemTime) -> impl Effect<(), io::Error, &'file File> {
  move |file: &mut &'file File| file.set_modified(when)
}

#[must_use]
pub fn set_file_permissions<'file>(
  permissions: Permissions,
) -> impl Effect<(), io::Error, &'file File> {
  move |file: &mut &'file File| file.set_permissions(permissions)
}

pub enum LockRecord {
  Existing,
  CreateIfMissing,
}

#[derive(Clone, Copy)]
pub enum AppendFile {
  Existing,
  CreateIfMissing,
  CreatePrivateIfMissing,
}

impl AppendFile {
  fn flags(self) -> Result<(rustix::fs::OFlags, rustix::fs::Mode), console_core_never::Never> {
    use rustix::fs::{Mode, OFlags};

    let append = OFlags::WRONLY | OFlags::APPEND | OFlags::CLOEXEC;

    Ok(match self {
      Self::Existing => (append, Mode::empty()),
      Self::CreateIfMissing => (
        append | OFlags::CREATE,
        Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::WGRP | Mode::ROTH,
      ),
      Self::CreatePrivateIfMissing => (append | OFlags::CREATE, Mode::RUSR | Mode::WUSR),
    })
  }
}

#[must_use]
pub fn open_append(
  at: impl AsRef<Path>,
  file: AppendFile,
) -> impl Effect<File, io::Error, LocalFiles> {
  move |_files: &mut LocalFiles| {
    let path = at.as_ref();
    let Ok((flags, mode)) = file.flags();

    console_operating_system_files::transactions::open_append(
      path,
      flags,
      mode,
      |destination, open_flags, permissions| {
        let checked = crate::location::checked(destination)?;
        let target = crate::location::Location::new(checked)?;
        target
          .open(open_flags, permissions)
          .map_err(io::Error::from)
      },
    )
  }
}

#[doc = "Open a readable and writable lock record while preserving its inode and bytes."]
#[must_use]
pub fn open_lock_record(
  at: &Path,
  record: LockRecord,
) -> impl Effect<File, io::Error, LocalFiles> {
  move |_files: &mut LocalFiles| {
    use rustix::fs::{Mode, OFlags};

    let flags = match record {
      LockRecord::Existing => OFlags::RDWR,
      LockRecord::CreateIfMissing => OFlags::RDWR | OFlags::CREATE,
    };
    let descriptor = rustix::fs::open(at, flags | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR)?;

    Ok(File::from(descriptor))
  }
}

#[doc = "Replace the contents of an open lock record while keeping its inode. The caller coordinates readers and writers."]
#[must_use]
pub fn write_lock_record<'file>(
  contents: fmt::Arguments<'_>,
) -> impl Effect<(), io::Error, &'file File> {
  move |file: &mut &'file File| {
    let _start = file.seek(SeekFrom::Start(0))?;
    file.set_len(0)?;
    file.write_fmt(contents)?;
    file.flush()
  }
}

#[must_use]
pub fn lock<'file>() -> impl Effect<(), io::Error, &'file File> {
  |file: &mut &'file File| file.lock()
}

#[must_use]
pub fn try_lock<'file>() -> impl Effect<(), TryLockError, &'file File> {
  |file: &mut &'file File| file.try_lock()
}

#[must_use]
pub fn try_lock_shared<'file>() -> impl Effect<(), TryLockError, &'file File> {
  |file: &mut &'file File| file.try_lock_shared()
}

#[must_use]
pub fn unlock<'file>() -> impl Effect<(), io::Error, &'file File> {
  |file: &mut &'file File| file.unlock()
}

#[must_use]
pub fn open<Dependency: FileSystem>(
  at: impl AsRef<Path>,
  options: &OpenOptions,
) -> impl Effect<File, io::Error, Dependency> {
  move |files: &mut Dependency| files.open(at.as_ref(), options)
}

#[must_use]
pub fn open_read_only<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<File, io::Error, Dependency> {
  move |files: &mut Dependency| files.open_read_only(at.as_ref())
}

#[must_use]
pub fn open_staged_copy(at: &Path) -> impl Effect<File, io::Error, LocalFiles> {
  move |_files: &mut LocalFiles| {
    use rustix::fs::{Mode, OFlags};

    let flags = OFlags::WRONLY
      | OFlags::CREATE
      | OFlags::TRUNC
      | OFlags::CLOEXEC
      | OFlags::NOFOLLOW
      | OFlags::NONBLOCK;
    let descriptor = rustix::fs::open(at, flags, Mode::RUSR | Mode::WUSR)?;
    Ok(File::from(descriptor))
  }
}

#[doc = "Open an existing kernel attribute for replacement without creating an inode."]
#[must_use]
pub fn open_kernel_attribute(at: &Path) -> impl Effect<File, io::Error, LocalFiles> {
  move |_files: &mut LocalFiles| {
    use rustix::fs::{Mode, OFlags};

    let flags = OFlags::WRONLY | OFlags::TRUNC | OFlags::CLOEXEC;
    let descriptor = rustix::fs::open(at, flags, Mode::empty())?;

    Ok(File::from(descriptor))
  }
}

#[must_use]
pub fn open_pipe_writer(at: &Path) -> impl Effect<File, io::Error, LocalFiles> {
  move |_files: &mut LocalFiles| {
    use crate::location::{Location, checked};

    transactions::open_pipe_writer(at, |destination, flags, mode| {
      let path = checked(destination)?;
      let target = Location::new(path)?;
      target.open(flags, mode).map_err(io::Error::from)
    })
  }
}

#[must_use]
pub fn read<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<Vec<u8>, io::Error, Dependency> {
  move |files: &mut Dependency| files.read(at.as_ref())
}

#[must_use]
pub fn read_text<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<String, io::Error, Dependency> {
  move |files: &mut Dependency| files.read_text(at.as_ref())
}

#[must_use]
pub fn read_directory<Dependency: FileSystem>(
  at: impl AsRef<Path>,
) -> impl Effect<ReadDir, io::Error, Dependency> {
  move |files: &mut Dependency| files.read_directory(at.as_ref())
}
