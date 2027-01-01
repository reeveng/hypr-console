//! Exercise the settings entry point without reading a user's configuration.

use console_device_external_programs::{LocalPrograms, Programs, command_for};
use std::io;
use std::process::Output;

fn status_bar(words: &[&str]) -> io::Result<Output> {
  let Ok(mut command) = command_for(env!("CARGO_BIN_EXE_console-status-bar"));

  command.env_clear().args(words);
  LocalPrograms.capture(&mut command)
}

#[test]
fn help_and_invalid_words_finish_before_the_command_needs_a_home() -> io::Result<()> {
  let help = status_bar(&["--help"])?;
  assert!(help.status.success());
  let usage = String::from_utf8(help.stdout).map_err(io::Error::other)?;
  assert!(usage.contains("console-status-bar"));
  assert!(help.stderr.is_empty());

  let invalid = status_bar(&["item", "unknown"])?;
  assert_eq!(invalid.status.code(), Some(2));
  assert!(invalid.stdout.is_empty());
  let error = String::from_utf8(invalid.stderr).map_err(io::Error::other)?;
  assert!(error.contains("ITEM"));

  let failed = status_bar(&["get"])?;
  assert_eq!(failed.status.code(), Some(1));
  assert!(failed.stdout.is_empty());
  assert_eq!(
    failed.stderr,
    b"console-status-bar: there is no home to keep the bar in\n"
  );

  Ok(())
}
