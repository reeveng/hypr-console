//! Where a snapshot rests while the power is off.
//!
//! effect's `KeyValueStore`, with its file-system layer and nothing else: a key
//! is a file in one directory and a value is that file's bytes, written whole
//! or not at all through `console-core-atomic-writes`. A key is one file name
//! and never a path, so no machine can name a file outside the directory it was
//! handed.
//!
//! It is here rather than beside `Machine` because a machine is arithmetic and
//! this is the disk; the actor is what saves, so the actor is what holds it.
//!
//! Absent and unreadable are two answers. A key nobody has set is `None`, which
//! means the machine starts fresh; a key that is there and cannot be read is a
//! fault, because starting fresh over it would overwrite what somebody saved.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, Ungone, Unwritten, Writer, gone, whole_with_folders};
use console_core_bytes::Bytes;
use console_core_never::Never;

#[derive(Debug)]
pub enum PlatformError {
  BadArgument(String),
  Get(PathBuf, ErrorKind),
  Set(Unwritten),
  Remove(Ungone),
}

impl fmt::Display for PlatformError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      PlatformError::BadArgument(key) => {
        write!(to, "{key:?} is not a key: a key is one file name")
      }
      PlatformError::Get(at, kind) => write!(to, "{}: reading it: {kind}", at.display()),
      PlatformError::Set(fault) => write!(to, "{fault}"),
      PlatformError::Remove(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for PlatformError {}

struct Key<'a>(&'a OsStr);

impl<'a> Key<'a> {
  fn parse(key: &'a str) -> Result<Self, PlatformError> {
    let basename = Path::new(key).file_name();
    let supplied = OsStr::new(key);

    match basename.map(|name| name.cmp(supplied)) {
      Some(Ordering::Equal) => Ok(Key(supplied)),
      Some(Ordering::Less | Ordering::Greater) | None => {
        Err(PlatformError::BadArgument(key.to_string()))
      }
    }
  }
}

impl AsRef<Path> for Key<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyValueStore {
  directory: PathBuf,
}

impl KeyValueStore {
  pub fn file_system(directory: PathBuf) -> Result<Self, Never> {
    Ok(KeyValueStore { directory })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn get<Files: FileSystem>(
    &self,
    key: &str,
  ) -> impl Effect<Option<Bytes>, PlatformError, Files> {
    move |files: &mut Files| {
      let at = self.at(key)?;

      match filesystem::read(&at).run(files) {
        Ok(bytes) => Ok(Some(Bytes::from(bytes))),
        Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
          Ordering::Equal => Ok(None),
          Ordering::Less | Ordering::Greater => Err(PlatformError::Get(at, fault.kind())),
        },
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn set<Files: Writer>(
    &self,
    key: &str,
    bytes: &[u8],
  ) -> impl Effect<(), PlatformError, Files> {
    move |files: &mut Files| {
      let at = self.at(key)?;

      whole_with_folders(&at, bytes)
        .run(files)
        .map_err(PlatformError::Set)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn remove<Files: Writer>(&self, key: &str) -> impl Effect<(), PlatformError, Files> {
    move |files: &mut Files| {
      let at = self.at(key)?;

      gone(&at).run(files).map_err(PlatformError::Remove)
    }
  }

  fn at(&self, key: &str) -> Result<PathBuf, PlatformError> {
    let checked = Key::parse(key)?;

    Ok(self.directory.join(checked))
  }
}
