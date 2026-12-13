//! Replay through an interpreter with POSIX positional parameters.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_shells_contract::{ReplayBackend, Script, Startup};

const REPLAY: &str =
  r#"if [ -n "$1" ]; then cd -- "$1"; fi; shift; if [ "$#" -gt 0 ]; then "$@"; fi; exec "$0" -i"#;

pub struct Posix(pub Startup);

impl ReplayBackend for Posix {
  fn script(&self) -> Result<Script, Never> {
    Ok(Script {
      startup: self.0,
      arguments: ["-c", REPLAY],
    })
  }
}
