//! Synchronous cleanup for a file or directory owned by one scope.

use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use super::{Effect, FileSystem, LocalFiles, remove_file, remove_folder_tree};

#[derive(Debug)]
enum Removal {
  File,
  Directory,
  Released,
}

#[doc = "Owns a temporary path until it is moved away or this guard leaves scope. Dropping the guard synchronously removes the file or directory tree, including during unwinding. Release locks and stop users of the path first."]
#[derive(Debug)]
#[must_use]
pub struct TemporaryPath {
  path: PathBuf,
  removal: Removal,
  failed: fn(&Path, io::Error),
}

impl TemporaryPath {
  #[doc = "Take responsibility for a private directory and all its contents."]
  pub fn directory(path: PathBuf, failed: fn(&Path, io::Error)) -> Result<Self, Never> {
    Ok(Self {
      path,
      removal: Removal::Directory,
      failed,
    })
  }

  #[doc = "Take responsibility for a single owned file or socket."]
  pub fn file(path: PathBuf, failed: fn(&Path, io::Error)) -> Result<Self, Never> {
    Ok(Self {
      path,
      removal: Removal::File,
      failed,
    })
  }

  #[doc = "After a successful rename, stop owning the old name before it can be reused."]
  pub fn moved(mut self) -> Result<(), Never> {
    self.removal = Removal::Released;

    Ok(())
  }

  fn clean(&mut self, files: &mut impl FileSystem) -> io::Result<()> {
    match std::mem::replace(&mut self.removal, Removal::Released) {
      Removal::Directory => remove_folder_tree(&self.path).run(files),
      Removal::File => remove_file(&self.path).run(files),
      Removal::Released => Ok(()),
    }
  }

  #[doc = "Remove the path now and deliver any failure to the caller, without a second attempt on drop."]
  pub fn remove(mut self) -> io::Result<()> {
    self.clean(&mut LocalFiles)
  }

  #[doc = "Release an owned path through the supplied filesystem. Report cleanup errors through the owner's callback, preserving the original operation's result."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn cleanup<Files: FileSystem>(mut self) -> impl Effect<(), Never, Files> {
    move |files: &mut Files| self.release(files)
  }

  fn release(&mut self, files: &mut impl FileSystem) -> Result<(), Never> {
    match self.clean(files) {
      Ok(()) => {}
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          (self.failed)(&self.path, fault)
        }
      },
    }

    Ok(())
  }
}

impl std::ops::Deref for TemporaryPath {
  type Target = Path;

  fn deref(&self) -> &Path {
    &self.path
  }
}

impl AsRef<Path> for TemporaryPath {
  fn as_ref(&self) -> &Path {
    &self.path
  }
}

impl AsRef<std::ffi::OsStr> for TemporaryPath {
  fn as_ref(&self) -> &std::ffi::OsStr {
    self.path.as_os_str()
  }
}

impl Drop for TemporaryPath {
  fn drop(&mut self) {
    match self.removal {
      Removal::Released => return,
      Removal::File | Removal::Directory => {}
    }

    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      |path: &mut Self| path.release(&mut LocalFiles),
      self,
      "an abandoned path must still be removed on unwind before another owner can reuse the name",
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn cleanup_waits_for_the_filesystem_and_does_not_retry()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("temporary-effect"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| eprintln!("{fault}"));
    let cleanup = owner.cleanup();
    LocalFiles::run(super::super::metadata(&path))?;
    let Ok(()) = LocalFiles::run(cleanup);
    assert!(
      matches!(LocalFiles::run(super::super::metadata(&path)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );

    Ok(())
  }

  #[test]
  fn cancelling_cleanup_still_removes_the_directory() -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("temporary-cancel"))?;
    let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| eprintln!("{fault}"));
    let cleanup = owner.cleanup::<LocalFiles>();
    LocalFiles::run(super::super::metadata(&path))?;
    drop(cleanup);
    assert!(
      matches!(LocalFiles::run(super::super::metadata(&path)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );

    Ok(())
  }

  #[test]
  fn dropping_a_directory_cleans_its_contents() -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("temporary-drop"))?;

    {
      let Ok(owner) = TemporaryPath::directory(path.clone(), |_, fault| eprintln!("{fault}"));
      LocalFiles::run(super::super::create_directory(&owner.join("child")))?;
    }

    assert!(
      matches!(LocalFiles::run(super::super::metadata(&path)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );

    Ok(())
  }

  #[test]
  fn a_moved_directory_cannot_delete_a_replacement_at_the_old_name()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("temporary-owner"))?;
    let Ok(owner) = TemporaryPath::directory(path, |_, fault| eprintln!("{fault}"));
    let old = owner.join("old");
    let new = owner.join("new");
    replace_moved_directory(&old, &new)?;
    check_replacement(&old, &new)?;
    owner.remove()?;
    assert!(
      matches!(LocalFiles::run(super::super::metadata(&old)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    );

    Ok(())
  }

  fn replace_moved_directory(old: &Path, new: &Path) -> io::Result<()> {
    LocalFiles::run(super::super::create_directory(old))?;
    let Ok(staging) =
      TemporaryPath::directory(old.to_path_buf(), |_, fault| eprintln!("{fault}"));
    LocalFiles::run(super::super::rename(old, new))?;
    LocalFiles::run(super::super::create_directory(old))?;
    let Ok(()) = staging.moved();
    Ok(())
  }

  fn check_replacement(old: &Path, new: &Path) -> io::Result<()> {
    LocalFiles::run(super::super::metadata(old))?;
    LocalFiles::run(super::super::metadata(new))?;
    Ok(())
  }
}
