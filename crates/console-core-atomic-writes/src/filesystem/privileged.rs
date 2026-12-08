//! Filesystem operations through held parent directories when running as root.

use std::fs::{File, Metadata, ReadDir};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use console_core_never::Never;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use rustix::process::{Gid, Uid};

use super::Ownership;
use crate::location::{Location, make_directories, open_directory};

pub(super) fn copy(from: &Path, to: &Path) -> io::Result<u64> {
  let input = open_read_only(from)?;
  let source = input.metadata()?;
  let bytes = crate::bytes_from_descriptor(OwnedFd::from(input), crate::MAX_FILE_READ_BYTES)?;
  let written = u64::try_from(bytes.len()).map_err(|_too_wide| io::ErrorKind::FileTooLarge)?;

  match written.cmp(&crate::MAX_FILE_READ_BYTES) {
    std::cmp::Ordering::Less => {}
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
      return Err(io::Error::from(io::ErrorKind::FileTooLarge));
    }
  }

  let target = location(to)?;
  let mode = Mode::from_raw_mode(source.mode() & 0o777);
  crate::commit(&target, to, &bytes, crate::Replacement::WithMode(mode))
    .map_err(io::Error::other)?;
  Ok(written)
}

pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
  let source = location(from)?;
  let target = location(to)?;
  fs::renameat(
    &source.directory,
    &source.name,
    &target.directory,
    &target.name,
  )?;
  Ok(())
}

pub(super) fn hard_link(from: &Path, to: &Path) -> io::Result<()> {
  let source = location(from)?;
  let target = location(to)?;
  fs::linkat(
    &source.directory,
    &source.name,
    &target.directory,
    &target.name,
    AtFlags::empty(),
  )?;
  Ok(())
}

pub(super) fn symbolic_link(from: &Path, to: &Path) -> io::Result<()> {
  let target = location(to)?;
  fs::symlinkat(from, &target.directory, &target.name)?;
  Ok(())
}

pub(super) fn set_owner(at: &Path, owner: Ownership) -> io::Result<()> {
  let target = location(at)?;
  let user = Uid::from_raw(owner.user);
  let group = Gid::from_raw(owner.group);
  fs::chownat(
    &target.directory,
    &target.name,
    Some(user),
    Some(group),
    AtFlags::SYMLINK_NOFOLLOW,
  )?;
  Ok(())
}

pub(super) fn create_folders(at: &Path) -> io::Result<()> {
  let checked_at = checked(at)?;
  make_directories(checked_at)?;
  Ok(())
}

pub(super) fn create_directory(at: &Path) -> io::Result<()> {
  let target = location(at)?;
  fs::mkdirat(&target.directory, &target.name, Mode::from_raw_mode(0o755))?;
  Ok(())
}

pub(super) fn remove(at: &Path, flags: AtFlags) -> io::Result<()> {
  let target = location(at)?;
  fs::unlinkat(&target.directory, &target.name, flags)?;
  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit083_no_path_as_root",
  expect(
    explicit083_no_path_as_root,
    reason = "the path names a leaf beneath the held parent descriptor and Linux remove_dir_all handles the leaf and its children without following symbolic links"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "Location takes the leaf from Path::file_name and pins its parent"
  )
)]
pub(super) fn remove_folder_tree(at: &Path) -> io::Result<()> {
  let target = location(at)?;
  let Ok(parent) = descriptor_path(&target.directory);
  std::fs::remove_dir_all(parent.join(&target.name))
}

pub(super) fn open_read_only(at: &Path) -> io::Result<File> {
  let target = location(at)?;
  let opened = target.open(OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty())?;
  Ok(File::from(opened))
}

pub(super) fn metadata(at: &Path) -> io::Result<Metadata> {
  let metadata = link_metadata(at)?;

  let Ok(kind) = kind_of(&metadata);

  match kind {
    Kind::Link => Err(io::Error::from(rustix::io::Errno::LOOP)),
    Kind::Other => Ok(metadata),
  }
}

pub(super) fn link_metadata(at: &Path) -> io::Result<Metadata> {
  let file = open_path(at)?;
  file.metadata()
}

fn open_path(at: &Path) -> io::Result<File> {
  let checked_at = checked(at)?;
  let descriptor = match checked_at.components().next_back() {
    Some(Component::Normal(_)) => {
      let target = Location::new(checked_at)?;
      target.open(OFlags::PATH, Mode::empty())?
    }
    Some(
      Component::CurDir | Component::RootDir | Component::ParentDir | Component::Prefix(_),
    )
    | None => open_directory(checked_at)?,
  };
  Ok(File::from(descriptor))
}

pub(super) fn canonicalize(at: &Path) -> io::Result<PathBuf> {
  let file = open_path(at)?;
  let metadata = file.metadata()?;

  let Ok(kind) = kind_of(&metadata);

  match kind {
    Kind::Link => Err(io::Error::from(rustix::io::Errno::LOOP)),
    Kind::Other => {
      let Ok(path) = descriptor_path(&file);
      let target = fs::readlink(path, Vec::new())?;
      Ok(PathBuf::from(std::ffi::OsString::from_vec(
        target.into_bytes(),
      )))
    }
  }
}

enum Kind {
  Link,
  Other,
}

fn kind_of(metadata: &Metadata) -> Result<Kind, Never> {
  Ok(match fs::FileType::from_raw_mode(metadata.mode()) {
    fs::FileType::Symlink => Kind::Link,
    fs::FileType::RegularFile
    | fs::FileType::Directory
    | fs::FileType::Fifo
    | fs::FileType::Socket
    | fs::FileType::CharacterDevice
    | fs::FileType::BlockDevice
    | fs::FileType::Unknown => Kind::Other,
  })
}

fn location(at: &Path) -> io::Result<Location> {
  let path = checked(at)?;
  let place = Location::new(path)?;
  Ok(place)
}

fn checked(at: &Path) -> io::Result<&Path> {
  for component in at.components() {
    match component {
      Component::ParentDir => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
      Component::RootDir | Component::CurDir | Component::Normal(_) | Component::Prefix(_) => {}
    }
  }

  Ok(at)
}

pub(super) fn read_link(at: &Path) -> io::Result<PathBuf> {
  let target = location(at)?;
  let link = fs::readlinkat(&target.directory, &target.name, Vec::new())?;
  Ok(PathBuf::from(std::ffi::OsString::from_vec(
    link.into_bytes(),
  )))
}

#[cfg_attr(
  dylint_lib = "explicit083_no_path_as_root",
  expect(
    explicit083_no_path_as_root,
    reason = "the checked directory is pinned by a descriptor before ReadDir opens that same directory through procfs"
  )
)]
pub(super) fn read_directory(at: &Path) -> io::Result<ReadDir> {
  let checked_at = checked(at)?;
  let descriptor = open_directory(checked_at)?;
  let Ok(path) = descriptor_path(&descriptor);
  std::fs::read_dir(path)
}

#[cfg_attr(
  dylint_lib = "explicit090_no_raw_descriptor",
  expect(
    explicit090_no_raw_descriptor,
    reason = "the descriptor number is used to format a procfs entry while its owner is alive"
  )
)]
fn descriptor_path(descriptor: &impl AsRawFd) -> Result<PathBuf, Never> {
  Ok(PathBuf::from(format!(
    "/proc/self/fd/{}",
    descriptor.as_raw_fd()
  )))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn privileged_file_access_rejects_symbolic_links_and_parent_components()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("privileged-files"),
    )?;
    let original = root.join("original");
    let link = root.join("link");
    crate::LocalFiles::run(crate::whole(&original, b"original"))?;
    symbolic_link(&original, &link)?;

    let kind = open_read_only(&link).map_err(|fault| fault.raw_os_error());
    assert!(matches!(kind, Err(Some(code)) if code == rustix::io::Errno::LOOP.raw_os_error()));
    let linked = link_metadata(&link)?;
    assert!(linked.file_type().is_symlink());

    #[cfg_attr(
      dylint_lib = "explicit086_no_climbing_join",
      expect(
        explicit086_no_climbing_join,
        reason = "this fixture deliberately submits a parent component and asserts that creation rejects it"
      )
    )]
    let climbed = create_directory(&root.join("unused/../outside"));
    assert!(matches!(climbed, Err(fault) if fault.kind() == io::ErrorKind::InvalidInput));

    Ok(())
  }
}
