//! A file observer reports which path changed or requests a full rescan.

use crate::FilePath;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileInvalidation {
  Modified(FilePath),
  Rescan,
}
