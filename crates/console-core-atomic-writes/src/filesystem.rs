//! File operations through a caller-supplied filesystem.

use std::fs::{File, FileType, Metadata, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::{Effect, LocalFiles};

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
enum Privilege {
  Root,
  User,
}

#[cfg(target_os = "linux")]
fn privilege() -> Result<Privilege, console_core_never::Never> {
  Ok(match rustix::process::geteuid().as_raw() {
    0 => Privilege::Root,
    _user => Privilege::User,
  })
}

pub trait FileSystem {
  fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64>;

  fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  fn hard_link(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  #[cfg(unix)]
  fn symbolic_link(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  #[cfg(unix)]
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
  all(target_os = "linux", dylint_lib = "explicit083_no_path_as_root"),
  expect(
    explicit083_no_path_as_root,
    reason = "each path-based standard library call in this provider is behind the effective-user check; the root branches use held directory descriptors"
  )
)]
impl FileSystem for LocalFiles {
  fn copy(&mut self, from: &Path, to: &Path) -> io::Result<u64> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::copy(from, to),
        Privilege::User => {}
      }
    }

    std::fs::copy(from, to)
  }

  fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::rename(from, to),
        Privilege::User => {}
      }
    }

    std::fs::rename(from, to)
  }

  fn hard_link(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::hard_link(from, to),
        Privilege::User => {}
      }
    }

    std::fs::hard_link(from, to)
  }

  #[cfg(unix)]
  fn symbolic_link(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::symbolic_link(from, to),
        Privilege::User => {}
      }
    }

    std::os::unix::fs::symlink(from, to)
  }

  #[cfg(unix)]
  fn set_owner(&mut self, at: &Path, owner: Ownership) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::set_owner(at, owner),
        Privilege::User => {}
      }
    }

    std::os::unix::fs::chown(at, Some(owner.user), Some(owner.group))
  }

  fn create_folders(&mut self, at: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::create_folders(at),
        Privilege::User => {}
      }
    }

    std::fs::create_dir_all(at)
  }

  fn remove_folder_tree(&mut self, at: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::remove_folder_tree(at),
        Privilege::User => {}
      }
    }

    std::fs::remove_dir_all(at)
  }

  fn create_directory(&mut self, at: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::create_directory(at),
        Privilege::User => {}
      }
    }

    std::fs::create_dir(at)
  }

  fn remove_directory(&mut self, at: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::remove(at, rustix::fs::AtFlags::REMOVEDIR),
        Privilege::User => {}
      }
    }

    std::fs::remove_dir(at)
  }

  fn remove_file(&mut self, at: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::remove(at, rustix::fs::AtFlags::empty()),
        Privilege::User => {}
      }
    }

    std::fs::remove_file(at)
  }

  fn metadata(&mut self, at: &Path) -> io::Result<Metadata> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::metadata(at),
        Privilege::User => {}
      }
    }

    std::fs::metadata(at)
  }

  fn link_metadata(&mut self, at: &Path) -> io::Result<Metadata> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::link_metadata(at),
        Privilege::User => {}
      }
    }

    std::fs::symlink_metadata(at)
  }

  fn canonicalize(&mut self, at: &Path) -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::canonicalize(at),
        Privilege::User => {}
      }
    }

    std::fs::canonicalize(at)
  }

  fn read_link(&mut self, at: &Path) -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::read_link(at),
        Privilege::User => {}
      }
    }

    std::fs::read_link(at)
  }

  fn open(&mut self, at: &Path, options: &OpenOptions) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => {
          return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "privileged opens require an explicit file operation",
          ));
        }
        Privilege::User => {}
      }
    }

    options.open(at)
  }

  fn open_read_only(&mut self, at: &Path) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => return privileged::open_read_only(at),
        Privilege::User => {}
      }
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
    #[cfg(target_os = "linux")]
    {
      let Ok(mode) = privilege();

      match mode {
        Privilege::Root => {
          return privileged::read_directory(at).map(|native| ReadDir {
            path: at.to_path_buf(),
            native,
          });
        }
        Privilege::User => {}
      }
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

  #[cfg(target_os = "linux")]
  {
    let Ok(mode) = privilege();

    match mode {
      Privilege::Root => return privileged::open_read_only(at).map(Into::into),
      Privilege::User => {}
    }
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

#[cfg(unix)]
#[must_use]
pub fn symbolic_link<Dependency: FileSystem>(
  from: impl AsRef<Path>,
  to: impl AsRef<Path>,
) -> impl Effect<(), io::Error, Dependency> {
  move |files: &mut Dependency| files.symbolic_link(from.as_ref(), to.as_ref())
}

#[cfg(unix)]
pub struct Ownership {
  pub user: u32,
  pub group: u32,
}

#[cfg(unix)]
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
