//! Contracts for bounded reads, exclusive creation and atomic publication.
#![forbid(unsafe_code)]

mod reading;
mod writing;

use console_core_never::Never;
use std::fmt;
use std::path::PathBuf;

pub use console_core_state_machine::portable::{Effect, run_shared};
pub use reading::{
  Reader, number, read, read_bounded_bytes, read_bounded_text, read_bytes, read_prefix,
  read_text, text_or_empty,
};
pub use writing::{
  WritePolicy, Writer, beside, gone, open_lock_file, publish, rename_without_overwriting,
  sync_parent_directory, whole, whole_in_new_file_with_folders, whole_with_folders,
  whole_with_folders_and_permissions, whole_with_permissions, whole_without_overwriting,
  write_and_sync,
};

pub const MAX_TEXT_BYTES: u32 = 16_777_216;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
  Text(String),
  Absent,
  Failed(String),
}

impl Stored {
  pub fn text(self) -> Result<Option<String>, Never> {
    Ok(match self {
      Stored::Text(text) => Some(text),
      Stored::Absent | Stored::Failed(_) => None,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread(pub PathBuf, pub String);

impl fmt::Display for Unread {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    let Unread(at, fault) = self;

    write!(to, "{}: {fault}", at.display())
  }
}

impl std::error::Error for Unread {}

#[derive(Debug)]
pub enum Unwritten {
  Making(PathBuf, std::io::Error),
  Filling(PathBuf, std::io::Error),
  Settling(PathBuf, std::io::Error),
  Moving(PathBuf, std::io::Error),
  Keeping(PathBuf, std::io::Error),
  Naming(PathBuf, std::io::Error),
  Cleaning(PathBuf, Box<Unwritten>, std::io::Error),
}

impl Unwritten {
  fn operation(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Making(..) => "creating",
      Self::Filling(..) => "writing",
      Self::Settling(..) | Self::Naming(..) => "syncing",
      Self::Keeping(..) => "preserving permissions and ownership for",
      Self::Moving(..) | Self::Cleaning(..) => "updating",
    })
  }
}

impl fmt::Display for Unwritten {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    let Ok(operation) = self.operation();

    match self {
      Self::Making(at, fault)
      | Self::Filling(at, fault)
      | Self::Settling(at, fault)
      | Self::Keeping(at, fault) => write!(
        to,
        "{}: {operation} the staging file failed ({fault})",
        at.display()
      ),
      Self::Moving(at, fault) => write!(
        to,
        "{}: {operation} by rename failed ({fault})",
        at.display()
      ),
      Self::Naming(holding, fault) => write!(
        to,
        "{}: {operation} directory after publication failed ({fault})",
        holding.display()
      ),
      Self::Cleaning(at, original, fault) => write!(
        to,
        "{original}. Cleanup failed while {operation} {} ({fault})",
        at.display()
      ),
    }
  }
}

impl std::error::Error for Unwritten {}

#[derive(Debug)]
pub struct Ungone(pub PathBuf, pub std::io::Error);

impl fmt::Display for Ungone {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    let Ungone(at, fault) = self;

    write!(to, "{} will not go away: {fault}", at.display())
  }
}

impl std::error::Error for Ungone {}
