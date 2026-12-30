//! Classify package-manager failures before the caller chooses how to report them.

use console_core_never::Never;
use console_core_schema::{Identity, Schema};
use std::io::{Error, ErrorKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Problem {
  DaemonDenied,
  DaemonMissing,
  DaemonUnavailable,
  Full,
  ReadOnly,
  Download,
  Denied,
  Missing,
}

impl Problem {
  pub fn diagnose(fault: &Error) -> Result<Option<Self>, Never> {
    let text = fault.to_string();
    let Ok(daemon) = Self::daemon(&text);

    match daemon {
      Some(problem) => return Ok(Some(problem)),
      None => {}
    }

    let rules: [(Self, Option<ErrorKind>, &[&str]); 5] = [
      (
        Self::Full,
        Some(ErrorKind::StorageFull),
        &["No space left on device"],
      ),
      (
        Self::ReadOnly,
        Some(ErrorKind::ReadOnlyFilesystem),
        &["Read-only file system"],
      ),
      (
        Self::Download,
        None,
        &["unable to download", "failed to download"],
      ),
      (
        Self::Denied,
        Some(ErrorKind::PermissionDenied),
        Self::DENIAL,
      ),
      (Self::Missing, Some(ErrorKind::NotFound), &[]),
    ];

    for (problem, kind, messages) in rules {
      let Ok(cause) = Identity::SCHEMA.when_equivalent(&kind, &Some(fault.kind()), || problem);
      let diagnostic = messages.iter().find_map(|phrase| text.split_once(phrase));

      match (cause, diagnostic) {
        (Some(_), _) | (_, Some(_)) => return Ok(Some(problem)),
        (None, None) => {}
      }
    }

    Ok(None)
  }

  const DENIAL: &'static [&'static str] = &["Permission denied", "Operation not permitted"];

  fn daemon(text: &str) -> Result<Option<Self>, Never> {
    let socket = text.lines().find_map(|line| {
      let _connection = line.split_once("connect to socket")?;
      let _daemon = line.split_once("daemon-socket/socket")?;
      Some(line)
    });
    let line = match socket {
      Some(line) => line,
      None => return Ok(None),
    };
    let denied = Self::DENIAL
      .iter()
      .find_map(|phrase| line.split_once(phrase));

    Ok(Some(
      match (denied, line.split_once("No such file or directory")) {
        (Some(_), _) => Self::DaemonDenied,
        (None, Some(_)) => Self::DaemonMissing,
        (None, None) => Self::DaemonUnavailable,
      },
    ))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn daemon_errors_take_priority_only_for_the_identified_socket() {
    let fault = Error::new(
      ErrorKind::StorageFull,
      "cannot connect to socket daemon-socket/socket: Permission denied",
    );
    assert_eq!(Problem::diagnose(&fault), Ok(Some(Problem::DaemonDenied)));
    let separate = Error::new(
      ErrorKind::StorageFull,
      "cannot connect to socket\ndaemon-socket/socket: Permission denied",
    );
    assert_eq!(Problem::diagnose(&separate), Ok(Some(Problem::Full)));
    let download = Error::new(ErrorKind::PermissionDenied, "unable to download");
    assert_eq!(Problem::diagnose(&download), Ok(Some(Problem::Download)));
  }
}
