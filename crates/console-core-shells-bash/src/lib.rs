//! Bash uses POSIX positional parameters for replay after loading its interactive configuration.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_shells_contract::{ReplayBackend, Script, Startup};
use console_core_shells_posix::Posix;

pub struct Bash;

impl ReplayBackend for Bash {
  fn script(&self) -> Result<Script, Never> {
    Posix(Startup::Interactive).script()
  }
}
