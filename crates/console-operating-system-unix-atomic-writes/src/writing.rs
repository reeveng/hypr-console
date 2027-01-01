//! Resolve publication policy against a retained directory on Unix.
use std::fs::{File, Permissions};
use std::io;
use std::path::{Path, PathBuf};

use crate::{LocalFiles, Replacement, ScopedFile, Ungone, Unwritten, WritePolicy, Writer};
use console_core_never::Never;

enum Parents {
  Existing,
  Create,
}

impl Parents {
  fn for_policy(policy: &WritePolicy) -> Result<Parents, Never> {
    Ok(match policy {
      WritePolicy::CreateWithFolders
      | WritePolicy::ReplaceWithFolders
      | WritePolicy::ReplaceWithFoldersAndPermissions(_) => Parents::Create,
      WritePolicy::Replace
      | WritePolicy::Publish
      | WritePolicy::Create
      | WritePolicy::ReplaceWithPermissions(_)
      | WritePolicy::WriteAndSync => Parents::Existing,
    })
  }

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
  type ScopedFile = ScopedFile;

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
    let Ok(parents) = Parents::for_policy(&policy);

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
