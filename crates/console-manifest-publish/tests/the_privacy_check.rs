use console_operating_system_atomic_writes::LocalFiles;
use std::path::Path;
use std::process::Output;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;

const PUBLISHER: &str = env!("CARGO_BIN_EXE_console-manifest-publish");
const EMAIL: &str = "release-fixture@example.invalid";

#[test]
fn an_offline_export_accepts_clean_files_and_refuses_the_local_git_email()
-> Result<(), Box<dyn std::error::Error>> {
  let (fixture, source, export) = prepared()?;
  let note = source.join("docs/note.txt");

  let passed = publish(&source, &export)?;
  assert!(passed.status.success(), "{passed:?}");

  let refused = dirty_export(&source, &export, &note)?;
  let diagnostics = String::from_utf8(refused.stderr)?;

  assert!(!refused.status.success());
  assert!(diagnostics.contains("docs/note.txt contains the configured Git email"));
  assert!(!diagnostics.contains(EMAIL));

  let removed = LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
    fixture,
  ));
  removed?;

  Ok(())
}

fn source_tree(fixture: &Path) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
  let source = fixture.join("source");
  let docs = LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
    source.join("docs"),
  ));
  docs?;
  let manifest = LocalFiles::run(console_operating_system_atomic_writes::whole(
    &source.join("desktop.conf"),
    b"[desktop]\n",
  ));
  manifest?;
  let note = source.join("docs/note.txt");
  let clean = LocalFiles::run(console_operating_system_atomic_writes::whole(
    &note,
    b"A release note.\n",
  ));
  clean?;

  Ok(source)
}

fn git_ready(source: &Path) -> Result<(), Box<dyn std::error::Error>> {
  let initialized = git(source, &["init", "--quiet"]);
  initialized?;
  let configured = git(source, &["config", "user.email", EMAIL]);
  configured?;
  let tracked = git(source, &["add", "desktop.conf", "docs/note.txt"]);
  tracked?;

  Ok(())
}

fn prepared() -> Result<
  (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf),
  Box<dyn std::error::Error>,
> {
  let empty = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("publish-local-privacy"),
  );
  let fixture = empty?;
  let source = source_tree(&fixture)?;
  git_ready(&source)?;

  Ok((fixture.clone(), source, fixture.join("export")))
}

fn dirty_export(
  source: &Path,
  export: &Path,
  note: &Path,
) -> Result<Output, Box<dyn std::error::Error>> {
  let text = format!("Personal contact {EMAIL}.\n");
  let identifiable = LocalFiles::run(console_operating_system_atomic_writes::whole(note, text.as_bytes()));
  identifiable?;
  publish(source, export).map_err(Into::into)
}

#[cfg(test)]
fn git(source: &Path, arguments: &[&str]) -> std::io::Result<()> {
  let Ok(mut command) = Program::Git.command();
  let run = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    command.current_dir(source).args(arguments),
  );
  let result = run?;

  assert!(result.success(), "git {arguments:?} returned {result}");
  Ok(())
}

fn publish(source: &Path, export: &Path) -> std::io::Result<Output> {
  console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(PUBLISHER);
      prepared_command
    }
    .current_dir(source)
    .env_remove("CONSOLE_HOST")
    .arg("--export-only")
    .arg(export),
  )
}
