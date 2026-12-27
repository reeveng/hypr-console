//! Anonymous shared files. A fixed extent permits writable mappings, while
//! immutable contents also allow the reader to cache a snapshot.

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, fcntl_get_seals, memfd_create};
use std::io;
use std::os::fd::{AsFd, OwnedFd};

const FIXED: SealFlags = SealFlags::GROW.union(SealFlags::SHRINK);
const IMMUTABLE: SealFlags = FIXED.union(SealFlags::WRITE);

pub fn anonymous(name: &str) -> io::Result<OwnedFd> {
  memfd_create(name, MemfdFlags::CLOEXEC).map_err(io::Error::from)
}

pub fn sealable(name: &str) -> io::Result<OwnedFd> {
  memfd_create(name, MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING).map_err(io::Error::from)
}

pub fn fixed_size(name: &str, length: u64) -> io::Result<OwnedFd> {
  let memory = sealable(name)?;
  rustix::fs::ftruncate(&memory, length)?;
  fix_size(&memory)?;
  Ok(memory)
}

pub fn fix_size(memory: impl AsFd) -> io::Result<()> {
  let checked_value = fcntl_add_seals(memory, FIXED)?;
  Ok(checked_value)
}

pub fn freeze(memory: impl AsFd) -> io::Result<()> {
  let checked_value = fcntl_add_seals(memory, IMMUTABLE | SealFlags::SEAL)?;
  Ok(checked_value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
  Resizable,
  WritableFixedSize,
  NoNewWriters,
  Immutable,
}

pub fn protection(memory: impl AsFd) -> io::Result<Protection> {
  let seals = fcntl_get_seals(memory)?;
  Ok(
    match (
      seals.contains(FIXED),
      seals.contains(SealFlags::WRITE),
      seals.contains(SealFlags::FUTURE_WRITE),
    ) {
      (false, _, _) => Protection::Resizable,
      (true, true, _) => Protection::Immutable,
      (true, false, true) => Protection::NoNewWriters,
      (true, false, false) => Protection::WritableFixedSize,
    },
  )
}
