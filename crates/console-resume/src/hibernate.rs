//! logind hands the running session to the kernel. No session files are
//! loaded or written here, even if the request is refused.

use console_core_external_programs::{Program, Programs};
use console_core_never::Never;
use console_operating_system_sleep::{Hibernate, LiveSession, Progress};
use std::io;

pub struct Logind<Provider>(pub Provider);

fn request() -> Result<std::process::Command, Never> {
  let Ok(mut command) = Program::Systemctl.command();
  command.args(["--check-inhibitors=yes", "hibernate"]);
  Ok(command)
}

impl<Provider: Programs> Hibernate for Logind<Provider> {
  type Target = LiveSession;
  type Error = io::Error;

  fn hibernate(&mut self, LiveSession: LiveSession) -> io::Result<Progress> {
    let Ok(mut command) = request();
    let reply = self.0.capture(&mut command)?;

    match reply.status.code() {
      Some(0) => Ok(Progress::Requested),
      Some(_) | None => {
        let diagnostic = std::str::from_utf8(&reply.stderr)
          .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Err(io::Error::other(format!(
          "{} {}",
          reply.status,
          diagnostic.trim()
        )))
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn hibernation_respects_inhibitors_and_never_asks_for_a_fallback() {
    let Ok(command) = request();
    assert!(
      command
        .get_args()
        .eq(["--check-inhibitors=yes", "hibernate"])
    );
  }
}
