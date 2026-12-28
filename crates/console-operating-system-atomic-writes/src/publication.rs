//! Only a successful exclusive create gives us a staging name to clean up.
//! The scope machine holds that obligation until rename. A later directory
//! sync failure reports uncertain durability and leaves the new name alone.

use super::{Location, Replacement, Unwritten, WriteStep, copy_ownership, remove_at};
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_core_state_machine::scope;
use console_operating_system_files_local::transactions;
use rustix::fs::{Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Permissions {
  Preserve,
  SetAfterWrite(Mode),
  AsCreated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Durability {
  FileAndDirectory,
  Runtime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
  create: Mode,
  permissions: Permissions,
  rename: RenameFlags,
  durability: Durability,
}

impl Replacement {
  fn plan(self) -> Result<Plan, Never> {
    let replace = Plan {
      create: Mode::from_raw_mode(0o644),
      permissions: Permissions::Preserve,
      rename: RenameFlags::empty(),
      durability: Durability::FileAndDirectory,
    };

    Ok(match self {
      Self::Allowed => replace,
      Self::Published => Plan {
        durability: Durability::Runtime,
        ..replace
      },
      Self::WithMode(mode) => Plan {
        create: Mode::RUSR | Mode::WUSR,
        permissions: Permissions::SetAfterWrite(mode),
        ..replace
      },
      Self::Rejected(mode) => Plan {
        create: mode,
        permissions: Permissions::AsCreated,
        rename: RenameFlags::NOREPLACE,
        ..replace
      },
    })
  }
}

pub(super) struct Publication<'a> {
  pub(super) target: &'a Location,
  pub(super) live: &'a Path,
  pub(super) staged: &'a Path,
  pub(super) bytes: &'a [u8],
}

impl Publication<'_> {
  pub(super) fn commit(
    self,
    replacement: Replacement,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    let name = self.staged.file_name().ok_or_else(|| {
      Unwritten::Making(self.staged.to_path_buf(), io::Error::from(Errno::INVAL))
    })?;
    let Ok(plan) = replacement.plan();
    let Ok(published) = scope::run(
      before,
      |steps| self.create(name, plan.create, steps).map_err(Err),
      |steps, file| self.fill(file, plan, steps),
      |steps, file, written| {
        drop(file);
        let moved = match written {
          Ok(()) => self.rename(name, plan.rename, steps),
          Err(fault) => Err(fault),
        };
        moved.map_err(|original| {
          let Ok(failure) = self.rollback(name, original);
          failure
        })
      },
    );
    published?;

    self.sync_directory(plan.durability, before)
  }

  fn rollback(&self, name: &OsStr, original: Unwritten) -> Result<Unwritten, Never> {
    Ok(match remove_at(self.target, name) {
      Ok(()) => original,
      Err(cleanup) => Unwritten::Cleaning(self.staged.to_path_buf(), Box::new(original), cleanup),
    })
  }

  fn create(
    &self,
    name: &OsStr,
    mode: Mode,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<File, Unwritten> {
    let making = |fault| Unwritten::Making(self.staged.to_path_buf(), fault);
    before(WriteStep::Create).map_err(making)?;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
    self
      .target
      .open_name(name, flags, mode)
      .map(File::from)
      .map_err(io::Error::from)
      .map_err(making)
  }

  fn fill(
    &self,
    file: &mut File,
    plan: Plan,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    self.prepare(file, plan.permissions, before)?;
    let filling = |fault| Unwritten::Filling(self.staged.to_path_buf(), fault);
    before(WriteStep::Write(file)).map_err(filling)?;
    file.write_all(self.bytes).map_err(filling)?;
    self.finish(file, plan, before)
  }

  fn prepare(
    &self,
    file: &File,
    permissions: Permissions,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    match permissions {
      Permissions::Preserve => {
        before(WriteStep::Preserve)
          .map_err(|fault| Unwritten::Keeping(self.live.to_path_buf(), fault))?;
        copy_ownership(self.target, self.live, file)
      }
      Permissions::SetAfterWrite(_) | Permissions::AsCreated => Ok(()),
    }
  }

  fn finish(
    &self,
    file: &File,
    plan: Plan,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    match plan.permissions {
      Permissions::SetAfterWrite(mode) => rustix::fs::fchmod(file, mode)
        .map_err(|fault| Unwritten::Keeping(self.live.to_path_buf(), io::Error::from(fault)))?,
      Permissions::Preserve | Permissions::AsCreated => {}
    }

    match plan.durability {
      Durability::Runtime => Ok(()),
      Durability::FileAndDirectory => before(WriteStep::SyncFile)
        .and_then(|()| transactions::sync_file(file).map_err(io::Error::from))
        .map_err(|fault| Unwritten::Settling(self.staged.to_path_buf(), fault)),
    }
  }

  fn rename(
    &self,
    name: &OsStr,
    flags: RenameFlags,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    let directory = &self.target.directory;
    before(WriteStep::Rename)
      .and_then(|()| {
        rustix::fs::renameat_with(directory, name, directory, &self.target.name, flags)
          .map_err(io::Error::from)
      })
      .map_err(|fault| Unwritten::Moving(self.live.to_path_buf(), fault))
  }

  fn sync_directory(
    &self,
    durability: Durability,
    before: &mut impl FnMut(WriteStep<'_>) -> io::Result<()>,
  ) -> Result<(), Unwritten> {
    match durability {
      Durability::Runtime => return Ok(()),
      Durability::FileAndDirectory => {}
    }

    let sync = before(WriteStep::SyncDirectory)
      .and_then(|()| rustix::fs::fsync(&self.target.directory).map_err(io::Error::from));

    sync.map_err(|fault| {
      let parent = self
        .live
        .parent()
        .reject(|path| path.as_os_str().is_empty());
      let holding = match parent {
        Some(path) => path,
        None => Path::new("."),
      };
      Unwritten::Naming(holding.to_path_buf(), fault)
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn replacement_policy_controls_exposure_overwrite_and_durability() {
    use Durability::{FileAndDirectory, Runtime};
    use Permissions::{AsCreated, Preserve, SetAfterWrite};
    let ordinary = Mode::from_raw_mode(0o644);
    let requested = Mode::from_raw_mode(0o640);
    let private = Mode::from_raw_mode(0o600);
    let replace = RenameFlags::empty();

    for (policy, create, permissions, rename, durability) in [
      (
        Replacement::Allowed,
        ordinary,
        Preserve,
        replace,
        FileAndDirectory,
      ),
      (Replacement::Published, ordinary, Preserve, replace, Runtime),
      (
        Replacement::WithMode(requested),
        private,
        SetAfterWrite(requested),
        replace,
        FileAndDirectory,
      ),
      (
        Replacement::Rejected(requested),
        requested,
        AsCreated,
        RenameFlags::NOREPLACE,
        FileAndDirectory,
      ),
    ] {
      assert_eq!(
        policy.plan(),
        Ok(Plan {
          create,
          permissions,
          rename,
          durability
        })
      );
    }
  }
}
