//! Anonymous shared files. A fixed extent permits writable mappings, while
//! immutable contents also allow the reader to cache a snapshot.

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, fcntl_get_seals, memfd_create};
use std::io;
use std::os::fd::{AsFd, OwnedFd};

const FIXED: SealFlags = SealFlags::GROW.union(SealFlags::SHRINK);
const IMMUTABLE: SealFlags = FIXED.union(SealFlags::WRITE);

pub fn anonymous(name: &str) -> io::Result<OwnedFd> {
  Ok(memfd_create(name, MemfdFlags::CLOEXEC)?)
}

pub fn sealable(name: &str) -> io::Result<OwnedFd> {
  Ok(memfd_create(
    name,
    MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
  )?)
}

pub fn fixed_size(name: &str, length: u64) -> io::Result<OwnedFd> {
  let memory = sealable(name)?;
  rustix::fs::ftruncate(&memory, length)?;
  fix_size(&memory)?;
  Ok(memory)
}

pub fn fix_size(memory: impl AsFd) -> io::Result<()> {
  Ok(fcntl_add_seals(memory, FIXED)?)
}

pub fn freeze(memory: impl AsFd) -> io::Result<()> {
  Ok(fcntl_add_seals(memory, IMMUTABLE | SealFlags::SEAL)?)
}

pub fn immutable(memory: impl AsFd) -> io::Result<bool> {
  Ok(fcntl_get_seals(memory)?.contains(IMMUTABLE))
}

pub fn writable_fixed_size(memory: impl AsFd) -> io::Result<bool> {
  let seals = fcntl_get_seals(memory)?;
  Ok(seals.contains(FIXED) && !seals.intersects(SealFlags::WRITE | SealFlags::FUTURE_WRITE))
}
