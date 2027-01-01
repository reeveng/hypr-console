//! Linux descriptor operations and access checks.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod directory;
pub mod selection;
pub mod transactions;

use std::io;
use std::path::Path;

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

impl Privilege {
  fn of_user(user: rustix::process::Uid) -> Self {
    match user.as_raw() {
      0 => Self::Root,
      _ => Self::Ordinary,
    }
  }
}

pub fn real_privilege() -> Result<Privilege, console_core_never::Never> {
  Ok(Privilege::of_user(rustix::process::getuid()))
}

pub fn effective_privilege() -> Result<Privilege, console_core_never::Never> {
  Ok(Privilege::of_user(rustix::process::geteuid()))
}

pub fn available_bytes(at: &Path) -> io::Result<Option<u64>> {
  let stat = rustix::fs::statvfs(at)?;
  Ok(stat.f_bavail.checked_mul(stat.f_frsize))
}

pub fn require_real_access(at: &Path, requested: RequiredAccess) -> io::Result<()> {
  let requested_2 = match requested {
    RequiredAccess::Execute => Access::EXEC_OK,
    RequiredAccess::ReadWrite => Access::READ_OK | Access::WRITE_OK,
  };
  access(at, requested_2).map_err(io::Error::from)
}

pub fn require_effective_executable(at: &Path) -> io::Result<()> {
  accessat(CWD, at, Access::EXEC_OK, AtFlags::EACCESS).map_err(io::Error::from)
}
