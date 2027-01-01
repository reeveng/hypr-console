#![cfg(unix)]

use std::ffi::OsStr;
use std::fs::Permissions;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::command_for;

type Failure = Box<dyn std::error::Error>;

struct FixtureDirectory;

impl AsRef<Path> for FixtureDirectory {
  fn as_ref(&self) -> &Path {
    Path::new(OsStr::from_bytes(b"bin-\xff"))
  }
}

#[test]
fn the_check_reports_all_results_without_starting_the_executables() -> Result<(), Failure> {
  let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("dependency-check"),
  )?;
  let directory = root.join(FixtureDirectory);
  LocalFiles::run(filesystem::create_directory(&directory))?;
  let executable = directory.join("present-tool");
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_permissions(
    &executable,
    b"",
    Permissions::from_mode(0o755),
  ))?;

  let Ok(mut check) = command_for(env!("CARGO_BIN_EXE_console-dependencies"));
  let _configured = check
    .args(["executable", "absent-tool", "present-tool"])
    .env("PATH", &directory);
  let answer =
    console_operating_system_processes::Effect::run(console_operating_system_processes::capture_output(), &mut check)?;
  let report = String::from_utf8(answer.stdout)?;

  assert_eq!(answer.status.code(), Some(1));
  assert_eq!(
    report,
    concat!(
      "missing  executable absent-tool\npresent  executable present-tool\n",
      "\nOne selected dependency is missing.\n"
    )
  );

  let Ok(mut report_only) = command_for(env!("CARGO_BIN_EXE_console-dependencies"));
  let _configured_report = report_only
    .args(["--report-only", "executable", "absent-tool", "present-tool"])
    .env("PATH", &directory);
  check_report_only(root, report, &mut report_only)
}

#[cfg(test)]
fn check_report_only(
  root: std::path::PathBuf,
  report: String,
  report_only: &mut std::process::Command,
) -> Result<(), Failure> {
  let reported =
    console_operating_system_processes::Effect::run(console_operating_system_processes::capture_output(), report_only)?;
  let reported_text = String::from_utf8(reported.stdout)?;

  assert!(reported.status.success());
  assert_eq!(reported_text, report);

  LocalFiles::run(filesystem::remove_folder_tree(root))?;

  Ok(())
}
