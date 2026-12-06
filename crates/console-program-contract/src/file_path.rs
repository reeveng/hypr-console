//! Paths carried through effects retain the host's filename bytes.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FilePath(Vec<u8>);

impl From<Vec<u8>> for FilePath {
  fn from(bytes: Vec<u8>) -> Self {
    Self(bytes)
  }
}

impl From<&str> for FilePath {
  fn from(text: &str) -> Self {
    Self(text.as_bytes().to_vec())
  }
}

impl From<String> for FilePath {
  fn from(text: String) -> Self {
    Self(text.into_bytes())
  }
}

impl AsRef<[u8]> for FilePath {
  fn as_ref(&self) -> &[u8] {
    &self.0
  }
}

#[cfg(all(unix, feature = "std"))]
mod unix {
  use std::ffi::OsStr;
  use std::os::unix::ffi::{OsStrExt, OsStringExt};
  use std::path::{Path, PathBuf};

  use super::FilePath;

  impl From<&Path> for FilePath {
    fn from(path: &Path) -> Self {
      Self(path.as_os_str().as_bytes().to_vec())
    }
  }

  impl From<PathBuf> for FilePath {
    fn from(path: PathBuf) -> Self {
      Self(path.into_os_string().into_vec())
    }
  }

  impl AsRef<Path> for FilePath {
    fn as_ref(&self) -> &Path {
      Path::new(OsStr::from_bytes(&self.0))
    }
  }
}
