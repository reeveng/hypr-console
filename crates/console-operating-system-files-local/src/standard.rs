//! Operations with the same standard library contract on every hosted target.
use std::fs::{File, Metadata, ReadDir};
use std::io;
use std::path::Path;

pub fn metadata(file: &File) -> io::Result<Metadata> {
  file.metadata()
}

pub fn path_metadata(at: &Path) -> io::Result<Metadata> {
  std::fs::metadata(at)
}

pub fn open_read_only(at: &Path) -> io::Result<File> {
  File::open(at)
}

pub fn read_directory(at: &Path) -> io::Result<ReadDir> {
  std::fs::read_dir(at)
}

pub fn remove_empty_directory(at: &Path) -> io::Result<()> {
  std::fs::remove_dir(at)
}
