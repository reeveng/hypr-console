//! The categories returned by this crate.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsHorizontalAnswer {
  Yes,
  No,
}

impl From<bool> for IsHorizontalAnswer {
  fn from(horizontal: bool) -> Self {
    match horizontal {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsVerticalAnswer {
  Yes,
  No,
}

impl From<bool> for IsVerticalAnswer {
  fn from(vertical: bool) -> Self {
    match vertical {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsCmdAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsNumberStartAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
  Reached,
  Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsCurrByteEqAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixMatch {
  Matches,
  Different,
}
