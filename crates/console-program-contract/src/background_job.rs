//! Requests for work with a lifetime independent of the program that starts it.

use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

use crate::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Idle,
  Running,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
  Start { job: Name, command: Command },
  Stop(Name),
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}
