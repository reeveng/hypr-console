use std::borrow::Cow;
use std::io;
use std::process::{Command, ExitStatus, Output};

use console_core_never::Never;
use console_program_lifetime::Effect;

use super::UpdateError;

pub trait UpdateProcesses {
  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn output<Dependency: UpdateProcesses>(
  command: &mut Command,
) -> impl Effect<String, UpdateError, Dependency> {
  move |processes: &mut Dependency| {
    let result = processes.capture(command)?;

    match result.status.code() {
      Some(0) => {}
      Some(_) | None => {
        let Ok(details) = diagnostic(&result.stderr);
        return Err(UpdateError::from(format!(
          "{command:?} exited with {}: {details}",
          result.status
        )));
      }
    }

    let output = String::from_utf8(result.stdout)?;
    Ok(output.trim().to_owned())
  }
}

pub fn diagnostic(bytes: &[u8]) -> Result<Cow<'_, str>, Never> {
  Ok(match std::str::from_utf8(bytes) {
    Ok(message) => Cow::Borrowed(message.trim()),
    Err(_stderr_not_utf8) => Cow::Owned(format!("{bytes:?}")),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn checked<Dependency: UpdateProcesses>(
  command: &mut Command,
) -> impl Effect<(), UpdateError, Dependency> {
  move |processes: &mut Dependency| {
    let status = processes.wait(command)?;

    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(UpdateError::from(format!(
        "{command:?} exited with {status}"
      ))),
    }
  }
}
