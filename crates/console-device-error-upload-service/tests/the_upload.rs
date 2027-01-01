//! Exercise the installed command against an isolated outbox and a local curl stub.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use console_core_never::Never;
use console_device_external_programs::{ExternalCommand, LocalPrograms, Program, command_for};
use console_device_internal_programs::{LocalInternalPrograms, current_command};
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_atomic_writes::filesystem::{self, TemporaryPath};
use console_operating_system_atomic_writes::{
  LocalFiles, text_or_empty, whole, whole_with_permissions,
};
use console_operating_system_relative_paths::RelativePath;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

const UPLOAD: &str = env!("CARGO_BIN_EXE_console-upload-errors");
const DSN: &str = "https://feedface@orbit.invalid/errors/1";

type Failure = Box<dyn std::error::Error>;

#[test]
fn an_orbit_crash_report_stays_queued_until_accepted() -> Result<(), Failure> {
  match console_operating_system_error_upload::local() {
    Ok(Some(_upload)) => {}
    Ok(None) => return Ok(()),
  }

  let root = private_outbox()?;
  let (mut upload, attempt) = upload_offline(&root)?;
  let Attempt {
    authorization,
    endpoint,
    report,
  } = attempt;
  assert_eq!(
    authorization.trim(),
    "X-Sentry-Auth: Sentry sentry_version=7, sentry_key=feedface"
  );
  assert_eq!(endpoint, "https://orbit.invalid/errors/api/1/envelope/");

  let (refused, accepted, remaining) = retries(&root.join("run/received"), &mut upload)?;
  assert_eq!(refused, report);
  assert_eq!(accepted, report);
  assert_eq!(remaining, "");

  Ok(())
}

fn private_outbox() -> Result<TemporaryPath, Failure> {
  let location = LocalTemporaryDirectories::run(private("console-upload-errors"))?;
  let Ok(root) = TemporaryPath::directory(location, |_, fault| {
    console_core_logging::warn!("removing upload test directory: {fault}");
  });
  let runtime = root.join("run");
  LocalFiles::run(filesystem::create_folders(&runtime))?;
  write_upload_receiver(&root)?;
  queue_crash(&root)?;

  Ok(root)
}

fn upload_offline(root: &Path) -> Result<(Command, Attempt), Failure> {
  let Ok(command) = command_for(UPLOAD);
  let Ok(mut upload) = isolated(command, root);
  let cat = LocalPrograms::run(Program::Cat.provide())?;
  upload
    .env("TEST_CAT", cat.get_program())
    .env("TEST_HTTP_STATUS", "000");
  successful(&mut upload)?;

  let attempt = first_attempt(&root.join("run"))?;

  Ok((upload, attempt))
}

struct Attempt {
  authorization: String,
  endpoint: String,
  report: String,
}

fn first_attempt(runtime: &Path) -> Result<Attempt, Failure> {
  let authorization = LocalFiles::run(text_or_empty(&runtime.join("auth")))?;
  let endpoint = LocalFiles::run(text_or_empty(&runtime.join("endpoint")))?;
  let received = runtime.join("received");
  let report = LocalFiles::run(filesystem::read_text(&received))?;
  let _unit = report
    .find("example.service")
    .ok_or("missing crash report")?;

  Ok(Attempt {
    authorization,
    endpoint,
    report,
  })
}

fn retries(received: &Path, upload: &mut Command) -> Result<(String, String, String), Failure> {
  upload.env("TEST_HTTP_STATUS", "503");
  let refused = receive_upload(received, upload)?;
  upload.env("TEST_HTTP_STATUS", "200");
  let accepted = receive_upload(received, upload)?;
  let remaining = receive_upload(received, upload)?;

  Ok((refused, accepted, remaining))
}

fn isolated(mut command: Command, root: &Path) -> Result<Command, Never> {
  command
    .env_clear()
    .env("HOME", root)
    .env("PATH", root)
    .env("XDG_RUNTIME_DIR", root.join("run"))
    .env("XDG_STATE_HOME", root.join("state"))
    .env("ORBIT_ERROR_DSN", DSN);

  Ok(command)
}

fn queue_crash(root: &Path) -> Result<(), Failure> {
  let state = root.join("state");
  LocalFiles::run(whole(&state, b"blocked"))?;
  let command = LocalInternalPrograms::run(current_command())?;
  let Ok(mut child) = isolated(command, root);
  child.args(["--ignored", "--exact", "queue_in_private_outbox"]);
  successful(&mut child)?;
  LocalFiles::run(filesystem::remove_file(state))?;

  Ok(())
}

#[test]
#[ignore = "run by queue_crash with private state and runtime directories"]
fn queue_in_private_outbox() {
  let Ok(destination) = LocalPlaces.variable_text("ORBIT_ERROR_DSN");

  match destination.as_deref() {
    Some(DSN) => {
      let Ok(()) =
        console_core_logging::orbit::keep_crash("example.service", format_args!("core-dump"));
    }
    Some(_) | None => {}
  }
}

fn receive_upload(received: &Path, upload: &mut Command) -> Result<String, Failure> {
  LocalFiles::run(filesystem::remove_file(received))?;
  successful(upload)?;
  let report = LocalFiles::run(text_or_empty(received))?;

  Ok(report)
}

fn successful(command: &mut Command) -> Result<(), Failure> {
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Failure::from(format!(
      "{:?} exited with {status}",
      command.get_program()
    ))),
  }
}

fn write_upload_receiver(root: &Path) -> Result<(), Failure> {
  let Ok(curl) = Program::Curl.name();
  let name = RelativePath::new(Path::new(curl))?;
  let at = root.join(name);
  let receiver = br#"#!/bin/sh
"$TEST_CAT" > "$XDG_RUNTIME_DIR/auth" || exit 1
for word
do
  case "$word" in
    @*.envelope) "$TEST_CAT" "${word#@}" > "$XDG_RUNTIME_DIR/received" || exit 1 ;;
    https://*) printf '%s' "$word" > "$XDG_RUNTIME_DIR/endpoint" ;;
  esac
done
printf '%s' "$TEST_HTTP_STATUS"
"#;
  LocalFiles::run(whole_with_permissions(
    &at,
    receiver,
    std::fs::Permissions::from_mode(0o755),
  ))?;

  Ok(())
}
