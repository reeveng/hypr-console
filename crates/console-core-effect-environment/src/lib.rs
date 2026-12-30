//! Read one named setting from a provider scoped to the program.
#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

pub trait Environment {
  type Value;
  type Error;

  fn lookup(&mut self, name: &str) -> Result<Option<Self::Value>, Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<P: Environment + ?Sized>(name: &str) -> impl Effect<Option<P::Value>, P::Error, P> {
  move |environment: &mut P| environment.lookup(name)
}
