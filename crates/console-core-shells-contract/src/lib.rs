//! A replay backend supplies fixed shell source. Its router appends the
//! saved shell, directory, and program words as positional arguments.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;

#[derive(Clone, Copy)]
pub enum Startup {
  Interactive,
  InheritedEnvironment,
}

pub struct Script {
  pub startup: Startup,
  pub arguments: [&'static str; 2],
}

pub trait ReplayBackend {
  fn script(&self) -> Result<Script, Never>;
}
