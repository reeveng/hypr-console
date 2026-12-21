//! Maintain directory watches and receive invalidations through a provider.
//! An empty read means the provider has no pending change in the requested
//! scope. A rescan means the caller must refresh its view of the entire scope.

#![no_std]
#![forbid(unsafe_code)]

use core::error::Error;

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;
pub use console_program_contract::file_changes::FileInvalidation;

mod batch;
pub mod recursive;

pub use batch::InvalidationBatch;

pub trait DirectoryWatch {
  type Path;
  type Error: Error;

  fn refresh(&self, folders: &[Self::Path]) -> Result<(), Never>;

  fn changed(&self, folders: &[Self::Path]) -> Result<Option<FileInvalidation>, Self::Error>;
}

pub trait DirectoryWatches {
  type Watch: DirectoryWatch;

  fn open(&mut self) -> Result<Self::Watch, <Self::Watch as DirectoryWatch>::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn open<Provider: DirectoryWatches>()
-> impl Effect<Provider::Watch, <Provider::Watch as DirectoryWatch>::Error, Provider> {
  Provider::open
}

#[must_use = "this effect does nothing until it is run"]
pub fn refresh<'watch, Watch: DirectoryWatch>(
  folders: &[Watch::Path],
) -> impl Effect<(), Never, &'watch Watch> {
  move |watch: &mut &'watch Watch| watch.refresh(folders)
}

#[must_use = "this effect does nothing until it is run"]
pub fn changed<'watch, Watch: DirectoryWatch>(
  folders: &[Watch::Path],
) -> impl Effect<Option<FileInvalidation>, Watch::Error, &'watch Watch> {
  move |watch: &mut &'watch Watch| watch.changed(folders)
}
