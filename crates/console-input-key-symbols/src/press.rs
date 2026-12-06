//! A translated key press and the modifiers effective when it was sent.

use console_core_never::Never;

use crate::Keysym;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
  pub key: Keysym,
  pub modifiers: u32,
  pub kind: KeyPressKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPressKind {
  Initial,
  Repeated,
}

impl KeyPress {
  pub const CONTROL: u32 = 1 << 2;

  pub fn unmodified(key: Keysym) -> Result<Self, Never> {
    Self::with_modifiers(key, 0)
  }

  pub fn with_modifiers(key: Keysym, modifiers: u32) -> Result<Self, Never> {
    Ok(Self {
      key,
      modifiers,
      kind: KeyPressKind::Initial,
    })
  }
}
