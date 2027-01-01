//! Cleanup may remove only the entry identified in the original directory.
#![cfg(target_os = "linux")]

use console_operating_system_atomic_writes::{LocalFiles, filesystem, read_bytes, whole};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system_linux_files::transactions::{
  entry_identity, open_path_directory, remove_if_same_entry,
};
use std::ffi::OsStr;
use std::io;

#[test]
fn cleanup_preserves_a_replacement_and_tolerates_a_missing_entry()
-> Result<(), Box<dyn std::error::Error>> {
  let temporary = LocalTemporaryDirectories::run(private("entry-identity"))?;
  let root = LocalFiles::run(filesystem::canonicalize(&temporary))?;
  let directory = open_path_directory(&root)?;
  let name = OsStr::new("listener");
  let path = root.join(name);
  LocalFiles::run(whole(&path, b"old"))?;
  let original = entry_identity(&directory, name)?;
  LocalFiles::run(filesystem::rename(&path, &root.join("renamed")))?;
  LocalFiles::run(whole(&path, b"replacement"))?;

  remove_if_same_entry(&directory, name, &original)?;
  assert_eq!(LocalFiles::run(read_bytes(&path))?, b"replacement");
  let replacement = entry_identity(&directory, name)?;
  let refused = remove_if_same_entry(&directory, OsStr::new("./listener"), &replacement);
  assert_eq!(
    refused.map_err(|error| error.kind()),
    Err(io::ErrorKind::InvalidInput)
  );
  remove_if_same_entry(&directory, name, &replacement)?;
  assert!(
    matches!(entry_identity(&directory, name), Err(error) if error.kind() == io::ErrorKind::NotFound)
  );
  remove_if_same_entry(&directory, name, &replacement)?;
  Ok(())
}
