//! A file observer reports which path changed or requests a full rescan.

use crate::FilePath;
use console_core_state_machine::{Never, batch::Merge};
use core::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileInvalidation {
  Modified(FilePath),
  Rescan,
}

#[doc = "Within one watch scope, two different paths require a full refresh."]
impl Merge for FileInvalidation {
  fn merge(self, later: Self) -> Result<Self, Never> {
    Ok(match (self, later) {
      (Self::Rescan, _) | (_, Self::Rescan) => Self::Rescan,
      (Self::Modified(earlier), Self::Modified(at)) => match earlier.cmp(&at) {
        Ordering::Equal => Self::Modified(at),
        Ordering::Less | Ordering::Greater => Self::Rescan,
      },
    })
  }
}
