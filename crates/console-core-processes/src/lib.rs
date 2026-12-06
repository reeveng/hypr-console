//! Host process output and exit, with deadlines and bounded output buffers.

use std::io;
use std::process::{Command, ExitStatus, Output};

pub use console_core_state_machine::portable::Effect;

#[cfg(unix)]
pub mod commands;
#[cfg(unix)]
pub mod pipe;

#[cfg(unix)]
#[must_use]
pub fn wait_for_exit() -> impl Effect<ExitStatus, io::Error, Command> {
  commands::command_status(commands::COMMAND_TIMEOUT)
}

#[cfg(not(unix))]
#[must_use]
pub fn wait_for_exit() -> impl Effect<ExitStatus, io::Error, Command> {
  Command::status
}

#[cfg(unix)]
#[must_use]
pub fn capture_output() -> impl Effect<Output, io::Error, Command> {
  |command: &mut Command| {
    command.stdin(std::process::Stdio::null());

    commands::capture_command(commands::COMMAND_BUDGET).run(command)
  }
}

#[cfg(not(unix))]
#[must_use]
pub fn capture_output() -> impl Effect<Output, io::Error, Command> {
  Command::output
}
