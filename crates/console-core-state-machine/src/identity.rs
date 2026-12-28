//! Identities survive reconnects. A grant is only meaningful in the live
//! table of the authenticated caller and is never an identity on the wire.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Device(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operation(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct User(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surface(pub u64);

#[doc = "Carry the same caller-issued identity on work and its reply. Use a fresh"]
#[doc = "identity for each submission, including a retry of the same value."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tagged<Id, T> {
  pub id: Id,
  pub value: T,
}

impl<Id, T: crate::EffectDependencies> crate::EffectDependencies for Tagged<Id, T> {
  fn services(&self) -> Result<&'static [crate::Service], crate::Never> {
    self.value.services()
  }
}

pub(crate) enum Fit {
  Same,
  Different,
}

impl From<bool> for Fit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}
