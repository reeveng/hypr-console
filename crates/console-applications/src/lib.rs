//! Every application this machine can open, in the order someone opens them.
//!
//! Applications come out in the order you actually use them: the ones you open
//! most, most often, and everything else alphabetically after them.
//!
//! What is typed is a name to the machine and a question to the browser. The
//! last row of the list offers to ask it, under whatever the machine answered
//! with, which is the answer to someone looking for something this machine
//! does not have or has under another name.

#![cfg_attr(not(feature = "desktop"), no_std)]

pub mod service;

#[cfg(feature = "desktop")]
pub mod cache;
#[cfg(feature = "desktop")]
pub mod counts;
#[cfg(feature = "desktop")]
pub mod entry;
#[cfg(feature = "desktop")]
pub mod found;
#[cfg(feature = "desktop")]
pub mod icons;
#[cfg(feature = "desktop")]
pub mod launch;
#[cfg(feature = "desktop")]
pub mod narrow;
#[cfg(feature = "desktop")]
pub mod terminal;
#[cfg(feature = "desktop")]
pub mod words;

#[cfg(feature = "desktop")]
use console_core_atomic_writes::{Effect, LocalFiles, filesystem::FileSystem};
#[cfg(feature = "desktop")]
use console_core_directory_listing::{Directories, LocalDirectories};

#[cfg(feature = "desktop")]
pub trait DesktopFiles {
  type Files: FileSystem;
  type Directories: Directories;

  fn files_and_directories(&mut self) -> (&mut Self::Files, &Self::Directories);
}

#[cfg(feature = "desktop")]
pub struct LocalDesktopFiles {
  files: LocalFiles,
  directories: LocalDirectories,
}

#[cfg(feature = "desktop")]
impl Default for LocalDesktopFiles {
  fn default() -> Self {
    Self {
      files: LocalFiles,
      directories: LocalDirectories,
    }
  }
}

#[cfg(feature = "desktop")]
impl LocalDesktopFiles {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

#[cfg(feature = "desktop")]
impl DesktopFiles for LocalDesktopFiles {
  type Files = LocalFiles;
  type Directories = LocalDirectories;

  fn files_and_directories(&mut self) -> (&mut Self::Files, &Self::Directories) {
    (&mut self.files, &self.directories)
  }
}
