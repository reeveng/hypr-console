//! Where the repository is, from wherever inside it a program was run.
//!
//! Four programs here only make sense run inside this tree: the theme writes
//! the palette into the files that spend it, the wallpaper is drawn out of the
//! same palette, the emulator reads the captured devices, and the publish
//! builds the public copy. Each of them was walking up to find the top on its
//! own, which is one decision -- what marks the top -- kept in four places
//! that could disagree about it.
//!
//! `desktop.conf` is the mark. It is at the top and nowhere else, and a
//! directory that has one is this repository by the same definition the rest
//! of the desktop uses.
//!
//! [`DEVICE_ROOT`] is where the same tree is checked out on the handheld,
//! which is what a deploy pushes into, what the engine applies from, and what a
//! program run outside any checkout falls back to.

use std::fmt;
use std::path::{Component, Path, PathBuf};

pub use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{Effect, filesystem};
use console_core_never::Never;

pub mod distribution;
pub mod sources;
pub mod tracked;

pub const MARK: &str = "desktop.conf";

pub const DEVICE_ROOT: &str = "/etc/console";
pub const RELEASE_ROOT: &str = "/etc/console/.release";
pub const RELEASE_MARKER: &str = ".git/console-release";

#[must_use = "this effect does nothing until it is run"]
pub fn installed_root<Dependency: FileSystem>() -> impl Effect<&'static Path, Never, Dependency> {
  |files: &mut Dependency| {
    let release = Path::new(RELEASE_ROOT);
    let observed = filesystem::metadata(release.join(MARK)).run(files);

    Ok(
      match RegularFile::from(observed.is_ok_and(|marker| marker.is_file())) {
        RegularFile::Regular => release,
        RegularFile::Other => Path::new(DEVICE_ROOT),
      },
    )
  }
}

enum CheckoutMarker {
  Present,
  Absent,
}

impl From<bool> for CheckoutMarker {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn release_root<Dependency: FileSystem>() -> impl Effect<&'static Path, Never, Dependency> {
  |files: &mut Dependency| {
    let Ok(installed) = installed_root().run(files);
    let observed = filesystem::metadata(installed.join(".git")).run(files);

    Ok(
      match CheckoutMarker::from(
        observed.is_ok_and(|entry| (entry.is_dir(), entry.is_file()) != (false, false)),
      ) {
        CheckoutMarker::Present => installed,
        CheckoutMarker::Absent => Path::new(RELEASE_ROOT),
      },
    )
  }
}

pub struct RelativePath<'a>(&'a Path);

#[derive(Debug)]
pub struct InvalidRelativePath(PathBuf);

impl fmt::Display for InvalidRelativePath {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(to, "expected a path below the checkout: {:?}", self.0)
  }
}

impl std::error::Error for InvalidRelativePath {}

impl<'a> RelativePath<'a> {
  pub fn new(path: &'a Path) -> Result<Self, InvalidRelativePath> {
    let mut parts = path.components();

    match parts.next() {
      Some(Component::Normal(_)) => {}
      Some(
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir,
      )
      | None => return Err(InvalidRelativePath(path.to_path_buf())),
    }

    match parts.find(|component| !matches!(component, Component::Normal(_))) {
      Some(_unsupported_component) => Err(InvalidRelativePath(path.to_path_buf())),
      None => Ok(Self(path)),
    }
  }
}

impl AsRef<Path> for RelativePath<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn above<Dependency: FileSystem>(
  here: &Path,
) -> impl Effect<Option<PathBuf>, Never, Dependency> {
  move |files: &mut Dependency| {
    for at in here.ancestors() {
      match filesystem::metadata(at.join(MARK)).run(files) {
        Ok(entry) => match RegularFile::from(entry.is_file()) {
          RegularFile::Regular => return Ok(Some(at.to_path_buf())),
          RegularFile::Other => {}
        },
        Err(_marker_unavailable) => continue,
      }
    }

    Ok(None)
  }
}

#[derive(Debug)]
pub enum NotFound {
  Nowhere(std::io::Error),
  Outside(PathBuf),
}

impl fmt::Display for NotFound {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      NotFound::Nowhere(fault) => write!(to, "no working directory: {fault}"),
      NotFound::Outside(here) => write!(
        to,
        "no {MARK} above {}; run this inside the repository",
        here.display()
      ),
    }
  }
}

impl std::error::Error for NotFound {}

pub trait WorkingDirectory: FileSystem {
  fn current_directory(&mut self) -> std::io::Result<PathBuf>;

  fn change_directory(&mut self, at: &Path) -> std::io::Result<()>;
}

impl WorkingDirectory for LocalFiles {
  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "the provider reads the working directory to select the caller's checkout"
    )
  )]
  fn current_directory(&mut self) -> std::io::Result<PathBuf> {
    std::env::current_dir()
  }

  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "the provider sets the working directory for child programs"
    )
  )]
  fn change_directory(&mut self, at: &Path) -> std::io::Result<()> {
    std::env::set_current_dir(at)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn root<Dependency: WorkingDirectory>() -> impl Effect<PathBuf, NotFound, Dependency> {
  |files: &mut Dependency| {
    let here = files.current_directory().map_err(NotFound::Nowhere)?;
    let Ok(above) = above(&here).run(files);
    above.ok_or(NotFound::Outside(here))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn change_directory<Dependency: WorkingDirectory>(
  at: &Path,
) -> impl Effect<(), std::io::Error, Dependency> {
  move |directory: &mut Dependency| directory.change_directory(at)
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn root() -> Result<PathBuf, std::io::Error> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
      .ancestors()
      .nth(2)
      .ok_or_else(|| std::io::Error::other("crate directory has no workspace parent"))?;

    LocalFiles::run(filesystem::canonicalize(workspace))
  }

  #[test]
  fn the_top_is_found_from_a_crate_inside_it() -> Result<(), std::io::Error> {
    let Ok(above) = LocalFiles::run(above(Path::new(env!("CARGO_MANIFEST_DIR"))));
    let root = root()?;

    assert_eq!(above, Some(root));

    Ok(())
  }

  #[test]
  fn it_is_the_same_answer_from_further_down() -> Result<(), std::io::Error> {
    let deep = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let Ok(above) = LocalFiles::run(above(&deep));
    let root = root()?;

    assert_eq!(above, Some(root));

    Ok(())
  }

  #[test]
  fn nothing_above_the_filesystem_holds_the_mark() {
    let Ok(above) = LocalFiles::run(above(Path::new("/")));

    assert_eq!(above, None);
  }
}
