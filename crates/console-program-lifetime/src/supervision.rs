//! Start a managed child or an independently interruptible group of processes.
//! The provider arranges cleanup when its parent exits. Dropping a managed
//! handle ends the work it represents and lets the provider reap it.

use core::error::Error;

use crate::Effect;

pub trait Supervision {
  type Command: ?Sized;
  type Child;
  type Group;
  type Error: Error;

  fn alongside(&mut self, command: &mut Self::Command) -> Result<Self::Child, Self::Error>;

  fn in_group(&mut self, command: &mut Self::Command) -> Result<Self::Group, Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn alongside<Provider: Supervision>(
  command: &mut Provider::Command,
) -> impl Effect<Provider::Child, Provider::Error, Provider> {
  move |provider: &mut Provider| provider.alongside(command)
}

#[must_use = "this effect does nothing until it is run"]
pub fn in_group<Provider: Supervision>(
  command: &mut Provider::Command,
) -> impl Effect<Provider::Group, Provider::Error, Provider> {
  move |provider: &mut Provider| provider.in_group(command)
}
