//! Pin a restricted launch to the owner's selection. Each lookup rejects
//! links. Children must remain under the pinned parent on the same mount.
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

const DIRECT: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);

pub enum Purpose {
  Inspect,
  Read,
  List,
}

pub fn direct(path: &Path, purpose: Purpose) -> io::Result<File> {
  let flags = match purpose {
    Purpose::Inspect => OFlags::PATH,
    Purpose::Read => OFlags::RDONLY | OFlags::NONBLOCK,
    Purpose::List => OFlags::RDONLY | OFlags::DIRECTORY,
  };
  let opened = openat2(CWD, path, flags | OFlags::CLOEXEC, Mode::empty(), DIRECT)?;
  Ok(File::from(opened))
}

pub fn reopen_directory(directory: &File) -> io::Result<File> {
  let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
  let opened = openat2(directory, ".", flags, Mode::empty(), DIRECT)?;
  Ok(File::from(opened))
}

/// Lend each name for the duration of the visit, including non-UTF-8 names.
pub fn entries(
  directory: &File,
  mut visit: impl FnMut(&OsStr) -> io::Result<()>,
) -> io::Result<()> {
  use std::os::unix::ffi::OsStrExt;

  for result in rustix::fs::Dir::read_from(directory)? {
    let entry = result?;
    visit(OsStr::from_bytes(entry.file_name().to_bytes()))?;
  }
  Ok(())
}

pub struct Name<'a>(&'a OsStr);

impl<'a> Name<'a> {
  pub fn checked(name: &'a OsStr) -> io::Result<Self> {
    use console_core_iteration::RejectSome;

    let leaf = Path::new(name).file_name().reject(|leaf| *leaf != name);
    leaf
      .map(Self)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
  }
}

impl AsRef<Path> for Name<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

pub fn child(directory: &File, name: &Name<'_>) -> io::Result<Option<File>> {
  let flags = DIRECT | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV;

  match openat2(
    directory,
    name.as_ref(),
    OFlags::PATH | OFlags::CLOEXEC,
    Mode::empty(),
    flags,
  ) {
    Ok(fd) => Ok(Some(File::from(fd))),
    Err(rustix::io::Errno::LOOP | rustix::io::Errno::XDEV | rustix::io::Errno::NOENT) => Ok(None),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

#[doc = "Allow an inherited descriptor only after admission. The launch owns"]
#[doc = "the pinned file until the child consumes this argument."]
#[cfg_attr(
  dylint_lib = "explicit090_no_raw_descriptor",
  expect(
    explicit090_no_raw_descriptor,
    reason = "Bubblewrap reads a descriptor number as an argument and Launch owns the pinned file until exec"
  )
)]
pub fn inherit(file: &File) -> io::Result<String> {
  rustix::io::fcntl_setfd(file, rustix::io::FdFlags::empty())?;
  Ok(file.as_raw_fd().to_string())
}
