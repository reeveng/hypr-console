use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Never {}

impl Never {
  pub fn absurd(self) -> ! {
    match self {}
  }
}

impl fmt::Display for Never {
  fn fmt(&self, _to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match *self {}
  }
}

impl core::error::Error for Never {}
