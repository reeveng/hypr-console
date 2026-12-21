use std::io;
use std::process::Command;

use super::Failure;

pub(super) fn checked(command: &mut Command) -> Result<(), Failure> {
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Box::new(io::Error::other(format!(
      "{command:?} exited with {status}"
    )))),
  }
}
