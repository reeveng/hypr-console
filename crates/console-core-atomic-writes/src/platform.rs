//! Host operations used by the shared directory-descriptor transaction.

use std::fs::File;
use std::path::Path;

use console_core_never::Never;
use rustix::fd::OwnedFd;
use rustix::fs::OFlags;
use rustix::io::{self, Errno};

use super::location::walk_directory;

#[cfg(target_os = "linux")]
pub(super) fn open_directory(path: &Path) -> Result<OwnedFd, Errno> {
  use rustix::fs::{CWD, Mode, ResolveFlags, openat2};

  let flags = super::location::DIRECTORY | OFlags::CLOEXEC;
  let resolve = ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;

  match openat2(CWD, path, flags, Mode::empty(), resolve) {
    Ok(directory) => Ok(directory),
    Err(Errno::NOSYS) => walk_directory(path, OFlags::PATH),
    Err(fault) => Err(fault),
  }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn open_directory(path: &Path) -> Result<OwnedFd, Errno> {
  walk_directory(path, OFlags::empty())
}

#[cfg(target_os = "linux")]
pub(super) fn stage_thread() -> Result<i32, Never> {
  Ok(rustix::thread::gettid().as_raw_pid())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn stage_thread() -> Result<u64, Never> {
  use std::sync::atomic::{AtomicU64, Ordering};

  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "the counter gives each thread a distinct staging name within this process"
    )
  )]
  static NEXT_THREAD: AtomicU64 = AtomicU64::new(1);
  std::thread_local! {
    static STAGE_THREAD: u64 = NEXT_THREAD.fetch_add(1, Ordering::Relaxed);
  }

  Ok(STAGE_THREAD.with(|thread| *thread))
}

#[cfg(target_vendor = "apple")]
pub(super) fn sync_file(file: &File) -> io::Result<()> {
  rustix::fs::fcntl_fullfsync(file)
}

#[cfg(not(target_vendor = "apple"))]
pub(super) fn sync_file(file: &File) -> io::Result<()> {
  rustix::fs::fsync(file)
}
