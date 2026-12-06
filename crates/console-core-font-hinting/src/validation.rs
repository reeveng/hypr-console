//! Validation policy for embedded font programs.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Validation {
  Pedantic,
  Compatible,
}

impl From<bool> for Validation {
  fn from(pedantic: bool) -> Self {
    match pedantic {
      true => Self::Pedantic,
      false => Self::Compatible,
    }
  }
}
