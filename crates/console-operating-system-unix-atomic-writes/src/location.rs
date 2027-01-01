//! A file name beneath one open directory, held for an entire transaction.
//!
//! Parent directories are opened without following symbolic or magic links.
//! Once opened, renames of their paths do not redirect operations on their
//! descriptors. File opens stay beneath that directory and refuse links too.
//! On Linux, openat2 resolves the directory in one call. When that call is
//! unavailable, or when building for macOS, the walker opens each component
//! with O_NOFOLLOW and holds its directory descriptor for the next.

use console_core_iteration::reject::*;
use console_core_never::Never;
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, Mode, OFlags, Stat};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path};

pub(super) const DIRECTORY: OFlags = OFlags::RDONLY
  .union(OFlags::DIRECTORY)
  .union(OFlags::NOFOLLOW);

pub(super) struct Location {
  pub(super) directory: OwnedFd,
  pub(super) name: OsString,
}

impl Location {
  pub(super) fn new(at: &Path) -> Result<Self, Errno> {
    let filename = at.file_name().ok_or(Errno::INVAL)?;
    let name = filename.to_os_string();
    let parent = match at.parent() {
      Some(parent) => parent,
      None => Path::new("."),
    };
    let directory = open_directory(parent)?;

    Ok(Self { directory, name })
  }

  pub(super) fn open(&self, flags: OFlags, mode: Mode) -> Result<OwnedFd, Errno> {
    self.open_name(&self.name, flags, mode)
  }

  pub(super) fn open_name(
    &self,
    name: &OsStr,
    flags: OFlags,
    mode: Mode,
  ) -> Result<OwnedFd, Errno> {
    let leaf = Path::new(name)
      .file_name()
      .reject(|leaf| *leaf != name)
      .ok_or(Errno::INVAL)?;

    rustix::fs::openat(
      &self.directory,
      leaf,
      flags | OFlags::CLOEXEC | OFlags::NOFOLLOW,
      mode,
    )
  }

  pub(super) fn metadata(&self) -> Result<Stat, Errno> {
    rustix::fs::statat(&self.directory, &self.name, AtFlags::SYMLINK_NOFOLLOW)
  }

  pub(super) fn remove(&self, name: &std::ffi::OsStr) -> Result<(), Errno> {
    rustix::fs::unlinkat(&self.directory, name, AtFlags::empty())
  }
}

pub(super) fn open_directory(at: &Path) -> Result<OwnedFd, Errno> {
  let path = match at.as_os_str().len() {
    0 => Path::new("."),
    1.. => at,
  };

  cfg_select! {
    target_os = "linux" => {
      use rustix::fs::{CWD, ResolveFlags, openat2};

      let resolve = ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;

      match openat2(CWD, path, DIRECTORY | OFlags::CLOEXEC, Mode::empty(), resolve) {
        Ok(directory) => Ok(directory),
        Err(Errno::NOSYS) => walk_directory(path, OFlags::PATH),
        Err(fault) => Err(fault),
      }
    }
    _ => { walk_directory(path, OFlags::empty()) }
  }
}

pub(super) fn walk_directory(at: &Path, traversing: OFlags) -> Result<OwnedFd, Errno> {
  let flags = DIRECTORY | traversing;
  let Ok(start) = starting_directory(at);
  let mut directory = rustix::fs::openat(
    rustix::fs::CWD,
    start,
    flags | OFlags::CLOEXEC,
    Mode::empty(),
  )?;

  for component in at.components() {
    let next = step(directory, component, Descent::Open(flags))?;
    directory = next;
  }

  rustix::fs::openat(&directory, ".", DIRECTORY | OFlags::CLOEXEC, Mode::empty())
}

fn starting_directory(at: &Path) -> Result<&Path, Never> {
  match at.components().next() {
    Some(Component::RootDir) => Ok(Path::new("/")),
    Some(
      Component::CurDir | Component::ParentDir | Component::Normal(_) | Component::Prefix(_),
    )
    | None => Ok(Path::new(".")),
  }
}

pub(super) fn make_directories(at: &Path) -> Result<OwnedFd, Errno> {
  make_directories_with_mode(at, Mode::from_raw_mode(0o755))
}

pub(super) fn make_directories_with_mode(at: &Path, mode: Mode) -> Result<OwnedFd, Errno> {
  let Ok(start) = starting_directory(at);
  let mut directory = open_directory(start)?;

  for component in at.components() {
    let next = step(directory, component, Descent::Create(mode))?;
    directory = next;
  }

  Ok(directory)
}

enum Descent {
  Open(OFlags),
  Create(Mode),
}

fn step(
  directory: OwnedFd,
  component: Component<'_>,
  descent: Descent,
) -> Result<OwnedFd, Errno> {
  let name = match component {
    Component::RootDir | Component::CurDir => return Ok(directory),
    Component::ParentDir => return descent.parent(&directory),
    Component::Normal(name) => name,
    Component::Prefix(_prefix) => return Err(Errno::INVAL),
  };

  descent.open(&directory, name)
}

impl Descent {
  fn parent(self, directory: &OwnedFd) -> Result<OwnedFd, Errno> {
    let flags = match self {
      Self::Open(flags) => flags,
      Self::Create(_) => DIRECTORY,
    };
    rustix::fs::openat(directory, "..", flags | OFlags::CLOEXEC, Mode::empty())
  }

  fn open(self, directory: &OwnedFd, name: &OsStr) -> Result<OwnedFd, Errno> {
    match self {
      Self::Open(flags) => {
        rustix::fs::openat(directory, name, flags | OFlags::CLOEXEC, Mode::empty())
      }
      Self::Create(mode) => descend(directory, name, mode),
    }
  }
}

fn descend(directory: &OwnedFd, name: &OsStr, mode: Mode) -> Result<OwnedFd, Errno> {
  match rustix::fs::openat(directory, name, DIRECTORY | OFlags::CLOEXEC, Mode::empty()) {
    Ok(opened) => Ok(opened),
    Err(Errno::NOENT) => make_child(directory, name, mode),
    Err(fault) => Err(fault),
  }
}

fn make_child(directory: &OwnedFd, name: &OsStr, mode: Mode) -> Result<OwnedFd, Errno> {
  let open = || rustix::fs::openat(directory, name, DIRECTORY | OFlags::CLOEXEC, Mode::empty());

  match rustix::fs::mkdirat(directory, name, mode) {
    Ok(()) => {
      rustix::fs::fsync(directory)?;
      open()
    }
    Err(Errno::EXIST) => open(),
    Err(fault) => Err(fault),
  }
}

pub(super) fn checked(at: &Path) -> std::io::Result<&Path> {
  for component in at.components() {
    match component {
      Component::ParentDir => return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput)),
      Component::RootDir | Component::CurDir | Component::Normal(_) | Component::Prefix(_) => {}
    }
  }

  Ok(at)
}
