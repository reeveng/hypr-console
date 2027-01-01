//! Every application this machine can open, in the order someone opens them.
//!
//! Applications come out in the order you actually use them: the ones you open
//! most, most often, and everything else alphabetically after them.
//!
//! What is typed is a name to the machine and a question to the browser. The
//! last row of the list offers to ask it, under whatever the machine answered
//! with, which is the answer to someone looking for something this machine
//! does not have or has under another name.

#![forbid(unsafe_code)]

pub use console_program_contract::applications as service;

pub mod cache;
pub mod counts;
pub mod entry;
pub mod found;
pub mod icons;
pub mod launch;
pub mod narrow;
pub mod terminal;
pub mod words;

use console_operating_system_atomic_writes::{Effect, LocalFiles, filesystem::FileSystem};
use console_operating_system_directory_listing::{Directories, LocalDirectories};

pub trait DesktopFiles {
  type Files: FileSystem;
  type Directories: Directories;

  fn files_and_directories(&mut self) -> (&mut Self::Files, &Self::Directories);
}

pub struct LocalDesktopFiles {
  files: LocalFiles,
  directories: LocalDirectories,
}

impl Default for LocalDesktopFiles {
  fn default() -> Self {
    Self {
      files: LocalFiles,
      directories: LocalDirectories,
    }
  }
}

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

impl DesktopFiles for LocalDesktopFiles {
  type Files = LocalFiles;
  type Directories = LocalDirectories;

  fn files_and_directories(&mut self) -> (&mut Self::Files, &Self::Directories) {
    (&mut self.files, &self.directories)
  }
}
