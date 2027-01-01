//! A nested desktop leaves nothing of itself running.
//!
//! The pool, the bar and the keyboard are started by `session-start`, and
//! killing their compositor reaches none of them -- they are reparented to the
//! user manager and stay. Nothing about a picture that came out right says
//! whether they are still there, which is why this was found by `ps` on an
//! evening when eight hundred of them had built up rather than by anything in
//! the tree.
//!
//! So this is pressed rather than reasoned about: one run of the thing someone
//! actually types, and then the question a person would ask afterwards -- is
//! anything still running out of that stage. The stage is named here so the
//! answer can be read off `/proc` without naming a single program, because the
//! programs are the ones the session chose and the list would go stale the
//! first time it chose another.
//! The wallpaper is owned directly by the runner and carries the same staged
//! environment, so it is included in the question even outside that scope.
//!
//! The VM must have a user manager and be able to take the desktop screenshot.

use console_core_iteration::reject::*;
use std::error::Error;
use std::io;
use std::process::Stdio;

use console_core_never::Never;
use console_operating_system::systemd::LocalSystemd;
use console_operating_system::systemd::{Scopes, scopes};

const STAGE: &str = "a-run-that-leaves-nothing";

#[test]
#[ignore = "run just test e2e-desktop in a disposable NixOS VM"]
fn a_nested_desktop_leaves_nothing_of_itself_running() -> Result<(), Box<dyn Error>> {
  let () = require_vm()?;
  let () = require_manager()?;
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("what-a-run-leaves"),
  )?;
  let shot = folder.join("what-a-run-leaves.png");
  let done = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    {
      let Ok(prepared_command) =
        console_device_external_programs::command_for(env!("CARGO_BIN_EXE_console-desktop"));
      prepared_command
    }
    .arg("shot")
    .arg(&shot)
    .env("CONSOLE_STAGE", STAGE)
    .stdout(Stdio::null())
    .stderr(Stdio::inherit()),
  );
  let captured = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(&shot),
  );
  let () = console_test_desktop::session::remove_tree(&folder)?;
  let () = finished(done, captured)?;
  let Ok(left) = still_holding(STAGE);

  assert!(
    left.is_empty(),
    "the run is over and {} processes are still running out of its stage: {}",
    left.len(),
    left.join(", ")
  );

  Ok(())
}

fn require_vm() -> Result<(), Box<dyn Error>> {
  let _ = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata("/etc/console-test-vm"),
  )
  .map_err(|cause| {
    io::Error::new(
      cause.kind(),
      "this test requires a VM. Run just test e2e-desktop",
    )
  })?;

  Ok(())
}

fn require_manager() -> Result<(), Box<dyn Error>> {
  let Ok(held) = LocalSystemd::run(scopes());

  match held {
    Scopes::Available => Ok(()),
    Scopes::Unavailable => Err(Box::<dyn Error>::from(io::Error::other(
      "the guest has no user manager",
    ))),
  }
}

fn finished(
  done: Result<std::process::ExitStatus, std::io::Error>,
  captured: io::Result<()>,
) -> Result<(), Box<dyn Error>> {
  let status = done?;

  match status.code() {
    Some(0) => {
      let () = captured?;

      Ok(())
    }
    Some(_) | None => Err(Box::<dyn Error>::from(io::Error::other(format!(
      "the nested compositor exited with {status}"
    )))),
  }
}

fn still_holding(stage: &str) -> Result<Vec<String>, Never> {
  let stage_path = format!(".stage/{stage}");
  let mark = stage_path.as_bytes();
  let mut found = Vec::new();
  let entries = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory("/proc"),
  ) {
    Ok(entries) => entries,
    Err(_unlisted) => return Ok(found),
  };

  for entry in entries.flatten() {
    let Ok(()) = note_process(&mut found, entry.path(), mark);
  }

  Ok(found)
}

fn note_process(
  found: &mut Vec<String>,
  at: std::path::PathBuf,
  mark: &[u8],
) -> Result<(), Never> {
  let Ok(line) = process_line(&at, mark);

  match line {
    Some(line_2) => found.push(line_2),
    None => {}
  }

  Ok(())
}

fn process_line(at: &std::path::Path, mark: &[u8]) -> Result<Option<String>, Never> {
  let pid = match at
    .file_name()
    .and_then(|name| name.to_str())
    .reject(|name| !name.chars().all(|digit| digit.is_ascii_digit()))
  {
    Some(pid) => pid.to_string(),
    None => return Ok(None),
  };
  let held = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(at.join("environ")),
  ) {
    Ok(held) => held,
    Err(_ended_or_not_ours) => return Ok(None),
  };

  named_process(at, &pid, &held, mark)
}

fn named_process(
  at: &std::path::Path,
  pid: &str,
  held: &[u8],
  mark: &[u8],
) -> Result<Option<String>, Never> {
  let path = held
    .windows(mark.len().max(1))
    .any(|bytes| bytes == mark)
    .then(|| at.join("comm"));

  match path {
    Some(comm) => {
      let Ok(said) = command_name(&comm);

      Ok(Some(format!("{pid} {said}")))
    }
    None => Ok(None),
  }
}

fn command_name(comm: &std::path::Path) -> Result<String, Never> {
  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(comm),
    ) {
      Ok(said) => match std::str::from_utf8(&said) {
        Ok(text) => text.trim().to_string(),
        Err(_invalid_text) => format!("{said:?}"),
      },
      Err(_ended) => "(ended while it was asked)".to_string(),
    },
  )
}
