//! Linux descriptor operations and access checks.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod access;

use std::io;
use std::path::Path;

pub use console_core_atomic_writes::filesystem::open_nonblocking_lock_file;
pub use console_operating_system_unix::{LocalFileDescriptors, RegularFiles, file_paths};
use rustix::fs::{Access, AtFlags, CWD, access, accessat};

pub enum RequiredAccess {
  Execute,
  ReadWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privilege {
  Root,
  Ordinary,
}

impl From<rustix::process::Uid> for Privilege {
  fn from(user: rustix::process::Uid) -> Self {
    match user.as_raw() {
      0 => Self::Root,
      _ => Self::Ordinary,
    }
  }
}

pub fn real_privilege() -> Result<Privilege, console_core_never::Never> {
  Ok(Privilege::from(rustix::process::getuid()))
}

pub fn effective_privilege() -> Result<Privilege, console_core_never::Never> {
  Ok(Privilege::from(rustix::process::geteuid()))
}

pub fn available_bytes(at: &Path) -> io::Result<Option<u64>> {
  let stat = rustix::fs::statvfs(at)?;
  Ok(stat.f_bavail.checked_mul(stat.f_frsize))
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the Linux permissions adapter checks access using the real user and group identifiers"
  )
)]
pub fn require_real_access(at: &Path, requested: RequiredAccess) -> io::Result<()> {
  let requested_2 = match requested {
    RequiredAccess::Execute => Access::EXEC_OK,
    RequiredAccess::ReadWrite => Access::READ_OK | Access::WRITE_OK,
  };
  access(at, requested_2).map_err(io::Error::from)
}

#[cfg_attr(
  dylint_lib = "explicit108_owned_host_operations",
  expect(
    explicit108_owned_host_operations,
    reason = "the Linux executable provider checks access using the effective user and group identifiers"
  )
)]
pub fn require_effective_executable(at: &Path) -> io::Result<()> {
  accessat(CWD, at, Access::EXEC_OK, AtFlags::EACCESS).map_err(io::Error::from)
}
