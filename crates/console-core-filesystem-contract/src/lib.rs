//! Filesystem effects whose implementations are supplied by the host.

#![forbid(unsafe_code)]

use std::fs::File;
use std::io;
use std::path::Path;

pub use console_core_state_machine::portable::Effect;

pub enum LinkResolution {
  Follow,
  RefuseFinalLink,
}

pub trait NonblockingFiles {
  #[doc = "Open for reading without blocking on the target or passing the handle to child programs."]
  fn open_nonblocking_read(&mut self, at: &Path, links: LinkResolution) -> io::Result<File>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn open_nonblocking_read<Dependency: NonblockingFiles>(
  at: &Path,
  links: LinkResolution,
) -> impl Effect<File, io::Error, Dependency> {
  move |files: &mut Dependency| files.open_nonblocking_read(at, links)
}
