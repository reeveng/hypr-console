//! Recovery and reporting policy for a typed failure.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recovery {
  Retryable,
  Fatal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Audience {
  Internal,
  UserVisible,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Classification {
  pub recovery: Recovery,
  pub audience: Audience,
}

pub trait Classified {
  fn classification(&self) -> Result<Classification, Never>;
}
