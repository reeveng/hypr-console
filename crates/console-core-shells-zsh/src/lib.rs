//! Zsh uses POSIX positional parameters for replay in an interactive invocation.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_shells_contract::{ReplayBackend, Script, Startup};
use console_core_shells_posix::Posix;

pub struct Zsh;

impl ReplayBackend for Zsh {
  fn script(&self) -> Result<Script, Never> {
    Posix(Startup::Interactive).script()
  }
}
