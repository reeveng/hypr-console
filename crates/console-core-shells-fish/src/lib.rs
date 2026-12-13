//! Fish passes arguments following its command into the argv list.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_shells_contract::{ReplayBackend, Script, Startup};

const REPLAY: &str = r#"set -l shell "$argv[1]"; set -l directory "$argv[2]"; set -e argv[1..2]; if test -n "$directory"; cd -- "$directory"; end; if set -q argv[1]; command $argv; end; exec "$shell" -i"#;

pub struct Fish;

impl ReplayBackend for Fish {
  fn script(&self) -> Result<Script, Never> {
    Ok(Script {
      startup: Startup::Interactive,
      arguments: ["-c", REPLAY],
    })
  }
}
