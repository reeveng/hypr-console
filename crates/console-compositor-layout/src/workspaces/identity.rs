//! Names and identities shared by workspace state and compositor adapters.

use alloc::boxed::Box;
use console_core_never::Never;
use core::{fmt, num::NonZeroU32};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct WorkspaceName(Box<str>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidWorkspaceName;

impl WorkspaceName {
  pub fn parse(name: &str) -> Result<Self, InvalidWorkspaceName> {
    let valid = match name.trim() {
      "" => false,
      _ => !name.chars().any(char::is_control),
    };

    valid
      .then(|| Self(Box::from(name)))
      .ok_or(InvalidWorkspaceName)
  }
}

impl fmt::Display for WorkspaceName {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(out)
  }
}

#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum SpecialWorkspace {
  #[default]
  Default,
  Named(WorkspaceName),
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum WorkspaceId {
  Number(NonZeroU32),
  Named(WorkspaceName),
  Special(SpecialWorkspace),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceOffsetError {
  Unnumbered,
  OutOfRange,
}

impl WorkspaceId {
  pub const FIRST: Self = Self::Number(NonZeroU32::MIN);

  pub fn numbered(number: u32) -> Result<Option<Self>, Never> {
    Ok(NonZeroU32::new(number).map(Self::Number))
  }

  pub fn offset(&self, step: i32) -> Result<Self, WorkspaceOffsetError> {
    let number = match self {
      Self::Number(number) => number.get(),
      Self::Named(_) | Self::Special(_) => return Err(WorkspaceOffsetError::Unnumbered),
    };
    let destination = number
      .checked_add_signed(step)
      .and_then(NonZeroU32::new)
      .ok_or(WorkspaceOffsetError::OutOfRange)?;

    Ok(Self::Number(destination))
  }
}

impl fmt::Display for WorkspaceId {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Number(number) => number.fmt(out),
      Self::Named(name) => write!(out, "name:{name}"),
      Self::Special(SpecialWorkspace::Default) => out.write_str("special"),
      Self::Special(SpecialWorkspace::Named(name)) => write!(out, "special:{name}"),
    }
  }
}
