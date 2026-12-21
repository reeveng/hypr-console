//! Linux descriptor operations and access checks.

use std::fs::File;
use std::io;
use std::path::Path;

use console_core_atomic_writes::LocalFiles;
pub use console_operating_system_unix::{LocalFileDescriptors, RegularFiles, file_paths};
use rustix::fs::{Access, AtFlags, CWD, Mode, OFlags, access, accessat, open};

use crate::Effect;

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the Linux permissions adapter checks access using the real user and group identifiers"
  )
)]
pub fn require_real_access(at: &Path, requested: Access) -> io::Result<()> {
  access(at, requested).map_err(io::Error::from)
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the Linux executable provider checks access using the effective user and group identifiers"
  )
)]
pub(super) fn require_effective_executable(at: &Path) -> io::Result<()> {
  accessat(CWD, at, Access::EXEC_OK, AtFlags::EACCESS).map_err(io::Error::from)
}

#[doc = "Open or create a private lock file without following its final path component or waiting for it to open."]
#[must_use = "this effect does nothing until it is run"]
pub fn open_nonblocking_lock_file(at: &Path) -> impl Effect<File, io::Error, LocalFiles> {
  move |_: &mut LocalFiles| {
    let flags =
      OFlags::WRONLY | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let descriptor = open(at, flags, Mode::RUSR | Mode::WUSR)?;

    Ok(File::from(descriptor))
  }
}
