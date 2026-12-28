//! File publication and durability operations supplied by the file service.

use std::fs::{File, Permissions};
use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use crate::{Effect, LocalFiles, Replacement, ScopedFile, Ungone, Unwritten};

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
  fn stage_name(&mut self, live: &Path) -> Result<PathBuf, Never>;

  fn open_lock_file(&mut self, at: &Path) -> io::Result<File>;

  fn open_scoped(&mut self, at: &Path) -> io::Result<ScopedFile>;

  fn write(&mut self, at: &Path, bytes: &[u8], policy: WritePolicy) -> Result<(), Unwritten>;

  fn rename_without_overwriting(&mut self, from: &Path, to: &Path) -> io::Result<()>;

  fn sync_parent_directory(&mut self, at: &Path) -> Result<(), Unwritten>;

  fn remove(&mut self, at: &Path) -> Result<(), Ungone>;
}

enum Parents {
  Existing,
  Create,
}

impl WritePolicy {
  fn parents(&self) -> Result<Parents, Never> {
    Ok(match self {
      Self::CreateWithFolders
      | Self::ReplaceWithFolders
      | Self::ReplaceWithFoldersAndPermissions(_) => Parents::Create,
      Self::Replace
      | Self::Publish
      | Self::Create
      | Self::ReplaceWithPermissions(_)
      | Self::WriteAndSync => Parents::Existing,
    })
  }
}

impl Parents {
  fn publish(self, at: &Path, bytes: &[u8], replacement: Replacement) -> Result<(), Unwritten> {
    match self {
      Self::Existing => crate::write_at(at, bytes, replacement),
      Self::Create => crate::whole_in_folders(at, bytes, replacement),
    }
  }

  fn with_permissions(
    self,
    at: &Path,
    bytes: &[u8],
    permissions: Permissions,
  ) -> Result<(), Unwritten> {
    match self {
      Self::Existing => {
        let target = crate::Location::new(at)
          .map_err(|fault| Unwritten::Making(at.to_path_buf(), io::Error::from(fault)))?;
        let mode = crate::requested_mode(at, permissions)?;
        crate::commit(&target, at, bytes, Replacement::WithMode(mode))
      }
      Self::Create => {
        let mode = crate::requested_mode(at, permissions)?;
        crate::whole_in_folders(at, bytes, Replacement::WithMode(mode))
      }
    }
  }
}

impl Writer for LocalFiles {
  fn stage_name(&mut self, live: &Path) -> Result<PathBuf, Never> {
    crate::staging_path(live)
  }

  fn open_lock_file(&mut self, at: &Path) -> io::Result<File> {
    crate::hold_lock_file(at)
  }

  fn open_scoped(&mut self, at: &Path) -> io::Result<ScopedFile> {
    ScopedFile::open_native(at)
  }

  fn write(&mut self, at: &Path, bytes: &[u8], policy: WritePolicy) -> Result<(), Unwritten> {
    let Ok(parents) = policy.parents();

    match policy {
      WritePolicy::WriteAndSync => crate::write_file_and_sync(at, bytes),
      WritePolicy::ReplaceWithPermissions(permissions)
      | WritePolicy::ReplaceWithFoldersAndPermissions(permissions) => {
        parents.with_permissions(at, bytes, permissions)
      }
      WritePolicy::Replace | WritePolicy::ReplaceWithFolders => {
        parents.publish(at, bytes, Replacement::Allowed)
      }
      WritePolicy::Publish => parents.publish(at, bytes, Replacement::Published),
      WritePolicy::Create | WritePolicy::CreateWithFolders => parents.publish(
        at,
        bytes,
        Replacement::Rejected(rustix::fs::Mode::from_raw_mode(0o644)),
      ),
    }
  }

  fn rename_without_overwriting(&mut self, from: &Path, to: &Path) -> io::Result<()> {
    crate::move_without_replacing(from, to)
  }

  fn sync_parent_directory(&mut self, at: &Path) -> Result<(), Unwritten> {
    crate::sync_parent(at)
  }

  fn remove(&mut self, at: &Path) -> Result<(), Ungone> {
    crate::remove(at)
  }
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
