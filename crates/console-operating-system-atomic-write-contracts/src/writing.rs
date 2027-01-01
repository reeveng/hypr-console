//! File publication and durability operations supplied by the file service.

use std::fs::{File, Permissions};
use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use crate::{Effect, Ungone, Unwritten};

pub enum WritePolicy {
  Replace,
  Publish,
  ReplaceWithPermissions(Permissions),
  Create,
  ReplaceWithFolders,
  ReplaceWithFoldersAndPermissions(Permissions),
  CreateWithFolders,
  WriteAndSync,
}

pub trait Writer {
  type ScopedFile;

  fn stage_name(&mut self, live: &Path) -> Result<PathBuf, Never>;

  fn open_lock_file(&mut self, at: &Path) -> io::Result<File>;

  fn open_scoped(&mut self, at: &Path) -> io::Result<Self::ScopedFile>;

  fn write(&mut self, at: &Path, bytes: &[u8], policy: WritePolicy) -> Result<(), Unwritten>;

  fn rename_without_overwriting(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  fn sync_parent_directory(&mut self, at: &Path) -> Result<(), Unwritten>;

  fn remove(&mut self, at: &Path) -> Result<(), Ungone>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn beside<FileWriter: Writer>(live: &Path) -> impl Effect<PathBuf, Never, FileWriter> {
  move |files: &mut FileWriter| files.stage_name(live)
}

#[doc = "Open a lock file and create it if needed, retaining the inode and bytes of an existing file."]
#[must_use = "this effect does nothing until it is run"]
pub fn open_lock_file<FileWriter: Writer>(at: &Path) -> impl Effect<File, io::Error, FileWriter> {
  move |files: &mut FileWriter| files.open_lock_file(at)
}

#[must_use = "this effect does nothing until it is run"]
pub fn whole<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::Replace)
}

#[doc = "Replace a runtime observation atomically without waiting for it to reach persistent storage."]
#[must_use = "this effect does nothing until it is run"]
pub fn publish<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::Publish)
}

#[must_use = "this effect does nothing until it is run"]
pub fn whole_with_permissions<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
  permissions: Permissions,
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::ReplaceWithPermissions(permissions))
}

#[must_use = "this effect does nothing until it is run"]
pub fn whole_without_overwriting<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::Create)
}

#[must_use = "this effect does nothing until it is run"]
pub fn whole_with_folders<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::ReplaceWithFolders)
}

#[must_use = "this effect does nothing until it is run"]
pub fn whole_with_folders_and_permissions<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
  permissions: Permissions,
) -> impl Effect<(), Unwritten, FileWriter> {
  write(
    at,
    bytes,
    WritePolicy::ReplaceWithFoldersAndPermissions(permissions),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn whole_in_new_file_with_folders<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::CreateWithFolders)
}

#[must_use = "this effect does nothing until it is run"]
pub fn write_and_sync<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
) -> impl Effect<(), Unwritten, FileWriter> {
  write(at, bytes, WritePolicy::WriteAndSync)
}

#[must_use = "this effect does nothing until it is run"]
fn write<FileWriter: Writer>(
  at: &Path,
  bytes: &[u8],
  policy: WritePolicy,
) -> impl Effect<(), Unwritten, FileWriter> {
  move |files: &mut FileWriter| files.write(at, bytes, policy)
}

#[must_use = "this effect does nothing until it is run"]
pub fn rename_without_overwriting<FileWriter: Writer>(
  from: &Path,
  to: &Path,
) -> impl Effect<(), io::Error, FileWriter> {
  move |files: &mut FileWriter| files.rename_without_overwriting(from, to)
}

#[must_use = "this effect does nothing until it is run"]
pub fn sync_parent_directory<FileWriter: Writer>(
  at: &Path,
) -> impl Effect<(), Unwritten, FileWriter> {
  move |files: &mut FileWriter| files.sync_parent_directory(at)
}

#[must_use = "this effect does nothing until it is run"]
pub fn gone<FileWriter: Writer>(at: &Path) -> impl Effect<(), Ungone, FileWriter> {
  move |files: &mut FileWriter| files.remove(at)
}
