//! Filesystem operations through held parent directories when running as root.

use std::fs::{File, Metadata, ReadDir};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use console_operating_system_files_local::transactions;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use rustix::process::{Gid, Uid};

use super::Ownership;
use crate::location::{
  Location, checked, make_directories, make_directories_with_mode, open_directory,
};

pub(super) fn copy(from: &Path, to: &Path) -> io::Result<u64> {
  let input = open_read_only(from)?;
  let source = input.metadata()?;
  let bytes = crate::bytes_from_file(input, crate::MAX_FILE_READ_BYTES)?;
  let written = copy_length(&bytes)?;
  publish_copy(to, &bytes, source.mode())?;
  Ok(written)
}

fn copy_length(bytes: &[u8]) -> io::Result<u64> {
  let written = u64::try_from(bytes.len()).map_err(|_too_wide| io::ErrorKind::FileTooLarge)?;

  match written.cmp(&crate::MAX_FILE_READ_BYTES) {
    std::cmp::Ordering::Less => {}
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
      return Err(io::Error::from(io::ErrorKind::FileTooLarge));
    }
  }

  Ok(written)
}

fn publish_copy(to: &Path, bytes: &[u8], source_mode: u32) -> io::Result<()> {
  let target = location(to)?;
  let permission_bits = fs::RawMode::try_from(source_mode & 0o777).map_err(io::Error::other)?;
  let mode = Mode::from_raw_mode(permission_bits);
  crate::commit(&target, to, bytes, crate::Replacement::WithMode(mode)).map_err(io::Error::other)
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

pub(super) fn create_private_folders(at: &Path) -> io::Result<()> {
  let checked_at = checked(at)?;
  let _directory = make_directories_with_mode(checked_at, Mode::RWXU)?;

  Ok(())
}

pub(super) fn create_directory(at: &Path, mode: Mode) -> io::Result<()> {
  let target = location(at)?;
  fs::mkdirat(&target.directory, &target.name, mode)?;
  Ok(())
}

pub(super) fn remove(at: &Path, flags: AtFlags) -> io::Result<()> {
  let target = location(at)?;
  fs::unlinkat(&target.directory, &target.name, flags)?;
  Ok(())
}

pub(super) fn remove_folder_tree(at: &Path) -> io::Result<()> {
  let target = location(at)?;
  let parent = transactions::descriptor_path(&target.directory)?;
  std::fs::remove_dir_all(parent.join(&target.name))
}

pub(super) fn open_read_only(at: &Path) -> io::Result<File> {
  let target = location(at)?;
  let opened = target.open(OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty())?;
  Ok(File::from(opened))
}

pub(super) fn metadata(at: &Path) -> io::Result<Metadata> {
  let metadata = link_metadata(at)?;
  require_direct_entry(&metadata)?;

  Ok(metadata)
}

fn require_direct_entry(metadata: &Metadata) -> io::Result<()> {
  (!metadata.file_type().is_symlink())
    .then_some(())
    .ok_or_else(|| io::Error::from(rustix::io::Errno::LOOP))
}

pub(super) fn link_metadata(at: &Path) -> io::Result<Metadata> {
  let file = open_path(at)?;
  file.metadata()
}

fn open_path(at: &Path) -> io::Result<File> {
  let checked_at = checked(at)?;
  let descriptor = match checked_at.components().next_back() {
    Some(Component::Normal(_)) => open_leaf(checked_at)?,
    Some(
      Component::CurDir | Component::RootDir | Component::ParentDir | Component::Prefix(_),
    )
    | None => open_directory(checked_at)?,
  };
  Ok(File::from(descriptor))
}

#[cfg(target_os = "linux")]
fn open_leaf(at: &Path) -> io::Result<OwnedFd> {
  let target = Location::new(at)?;
  target
    .open(OFlags::PATH, Mode::empty())
    .map_err(io::Error::from)
}

#[cfg(not(target_os = "linux"))]
fn open_leaf(_at: &Path) -> io::Result<OwnedFd> {
  Err(io::Error::from(io::ErrorKind::Unsupported))
}

pub(super) fn canonicalize(at: &Path) -> io::Result<PathBuf> {
  let file = open_path(at)?;
  let metadata = file.metadata()?;
  require_direct_entry(&metadata)?;
  let path = transactions::descriptor_path(&file)?;
  let target = fs::readlink(path, Vec::new())?;

  Ok(PathBuf::from(std::ffi::OsString::from_vec(
    target.into_bytes(),
  )))
}

fn location(at: &Path) -> io::Result<Location> {
  let path = checked(at)?;
  let place = Location::new(path)?;
  Ok(place)
}

pub(super) fn read_link(at: &Path) -> io::Result<PathBuf> {
  let target = location(at)?;
  let link = fs::readlinkat(&target.directory, &target.name, Vec::new())?;
  Ok(PathBuf::from(std::ffi::OsString::from_vec(
    link.into_bytes(),
  )))
}

pub(super) fn read_directory(at: &Path) -> io::Result<ReadDir> {
  let checked_at = checked(at)?;
  let descriptor = open_directory(checked_at)?;
  let path = transactions::descriptor_path(&descriptor)?;
  std::fs::read_dir(path)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
  use super::*;

  #[test]
  fn privileged_file_access_rejects_symbolic_links_and_parent_components()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("privileged-files"),
    )?;
    check_link(&root)?;
    check_parent(&root)
  }

  fn check_link(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let original = root.join("original");
    let link = root.join("link");
    crate::LocalFiles::run(crate::whole(&original, b"original"))?;
    symbolic_link(&original, &link)?;

    let kind = open_read_only(&link).map_err(|fault| fault.raw_os_error());
    assert!(matches!(kind, Err(Some(code)) if code == rustix::io::Errno::LOOP.raw_os_error()));
    let linked = link_metadata(&link)?;
    assert!(linked.file_type().is_symlink());
    Ok(())
  }

  fn check_parent(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let climbed = create_directory(&root.join("unused/../outside"), Mode::RWXU);
    assert!(matches!(climbed, Err(fault) if fault.kind() == io::ErrorKind::InvalidInput));

    Ok(())
  }
}
