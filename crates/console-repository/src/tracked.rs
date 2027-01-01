//! What git holds in a checkout, as paths inside it.
//!
//! Three programs asked `git ls-files` and each decided on its own what a git
//! that would not answer meant. The publish called it a fault, a test skipped,
//! and the rename called it a tree with nothing in it -- so a rename run where
//! git refused finished, said nothing was written, and had renamed nothing.
//! An empty list is an answer about the tree; a git that did not run is not,
//! and the two are kept apart here so no caller can mistake one for the other.
//!
//! The names come back as the bytes git wrote rather than as text, because a
//! file whose name is not UTF-8 is still a file in the tree, and reading it
//! lossily would hand a caller a path that does not exist.

use console_core_iteration::reject::*;
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use console_device_external_programs::ExternalCommand as _;
pub use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Effect, Program, Programs};

use console_operating_system_relative_paths::{InvalidRelativePath, RelativePath};

#[derive(Debug)]
pub enum Untracked {
  NoGit(std::io::Error),
  Failed(ExitStatus, String),
  InvalidPath(InvalidRelativePath),
}

impl fmt::Display for Untracked {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Untracked::NoGit(fault) => write!(to, "git could not be run: {fault}"),
      Untracked::Failed(status, said) => {
        write!(to, "git would not list what is tracked ({status}): {said}")
      }
      Untracked::InvalidPath(fault) => write!(to, "git listed an invalid path: {fault}"),
    }
  }
}

impl std::error::Error for Untracked {}

#[must_use = "this effect does nothing until it is run"]
pub fn tracked<Dependency: Programs>(
  root: &Path,
) -> impl Effect<Vec<PathBuf>, Untracked, Dependency> {
  move |programs: &mut Dependency| read_tracked(root, programs)
}

fn read_tracked(root: &Path, programs: &mut impl Programs) -> Result<Vec<PathBuf>, Untracked> {
  let Ok(mut asking) = Program::Git.command();

  asking.arg("-C").arg(root).args(["ls-files", "-z"]);
  let done = programs.capture(&mut asking).map_err(Untracked::NoGit)?;

  match done.status.code() {
    Some(0) => {}
    Some(_) | None => {
      let said = match String::from_utf8(done.stderr) {
        Ok(text) => text.trim().to_owned(),
        Err(fault) => format!("{:?}", fault.as_bytes()),
      };

      return Err(Untracked::Failed(done.status, said));
    }
  }

  tracked_paths(&done.stdout)
}

fn tracked_paths(listing: &[u8]) -> Result<Vec<PathBuf>, Untracked> {
  listing
    .split(|byte| *byte == 0)
    .reject(|name| name.is_empty())
    .map(|name| {
      let path = PathBuf::from(OsStr::from_bytes(name));

      RelativePath::new(&path).map_err(Untracked::InvalidPath)?;

      Ok(path)
    })
    .collect()
}
