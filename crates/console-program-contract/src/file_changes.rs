//! A file observer reports which path changed or requests a full rescan.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileInvalidation {
  Changed(PathBuf),
  Rescan,
}
