//! Check nonempty paths for normal components after lexical normalization.
//! This check does not access the filesystem or resolve symbolic links.

use std::fmt;
use std::path::{Component, Path, PathBuf};

pub struct RelativePath<'a>(&'a Path);

#[derive(Debug)]
pub struct InvalidRelativePath(PathBuf);

impl fmt::Display for InvalidRelativePath {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      to,
      "expected a relative path with only normal components: {:?}",
      self.0
    )
  }
}

impl std::error::Error for InvalidRelativePath {}

impl<'a> RelativePath<'a> {
  pub fn new(path: &'a Path) -> Result<Self, InvalidRelativePath> {
    let mut checked = None;

    for part in path.components() {
      match part {
        Component::Normal(_) => checked = Some(Self(path)),
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
          return Err(InvalidRelativePath(path.to_path_buf()));
        }
      }
    }

    checked.ok_or_else(|| InvalidRelativePath(path.to_path_buf()))
  }
}

impl AsRef<Path> for RelativePath<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_checked_path_joins_to_any_base() -> Result<(), InvalidRelativePath> {
    let path = Path::new("downloads/book.epub");
    let relative = RelativePath::new(path)?;
    assert_eq!(relative.as_ref(), path);
    assert_eq!(
      Path::new("home").join(relative),
      Path::new("home/downloads/book.epub")
    );

    Ok(())
  }

  #[test]
  fn a_path_must_start_with_a_name_and_never_ascend() -> Result<(), String> {
    for name in ["", ".", "./book", "/book", "..", "../book", "books/../book"] {
      match RelativePath::new(Path::new(name)) {
        Err(InvalidRelativePath(rejected)) => assert_eq!(rejected, Path::new(name)),
        Ok(_) => return Err(format!("accepted {name:?}")),
      }
    }

    Ok(())
  }
}
