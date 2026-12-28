//! Watch the revision of one granted directory. Coalesce any number of changes into one rescan.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_operating_system_file_watching::{DirectoryWatch, FileInvalidation};
use core::{cell::Cell, convert::Infallible};

pub struct Watch<'a> {
  revision: &'a Cell<u64>,
  seen: Cell<u64>,
}

impl<'a> Watch<'a> {
  pub fn open(revision: &'a Cell<u64>) -> Result<Self, Never> {
    Ok(Self {
      revision,
      seen: Cell::new(revision.get()),
    })
  }
}

impl DirectoryWatch for Watch<'_> {
  type Error = Infallible;
  type Path = ();

  fn refresh(&self, _: &[()]) -> Result<(), Never> {
    self.seen.set(self.revision.get());
    Ok(())
  }

  fn changed(&self, folders: &[()]) -> Result<Option<FileInvalidation>, Infallible> {
    match folders {
      [] => Ok(None),
      [_, ..] => {
        let next = self.revision.get();
        let previous = self.seen.replace(next);
        Ok((previous != next).then_some(FileInvalidation::Rescan))
      }
    }
  }
}
