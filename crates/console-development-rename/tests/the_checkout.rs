use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Output;

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::whole;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;

type Failure = Box<dyn Error>;

const RENAME: &str = env!("CARGO_BIN_EXE_console-rename");

fn tree(named: &str) -> Result<PathBuf, Failure> {
  let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(named),
  )?;

  LocalFiles::run(whole(&at.join("desktop.conf"), b"[packages]\n"))?;
  LocalFiles::run(whole(&at.join("notes.txt"), b"the console-lamp is on\n"))?;

  Ok(at)
}

fn renaming(at: &Path) -> Result<Output, Failure> {
  let above = at.parent().ok_or("a directory above")?;
  let done = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(RENAME);
      prepared_command
    }
    .args(["console-lamp", "console-light"])
    .current_dir(at)
    .env_remove("GIT_DIR")
    .env_remove("GIT_WORK_TREE")
    .env("GIT_CEILING_DIRECTORIES", above),
  )?;

  Ok(done)
}

#[test]
fn a_tree_git_will_not_list_is_a_failure_and_not_a_tree_with_nothing_in_it() -> Result<(), Failure>
{
  let at = tree("rename-no-checkout")?;

  let done = renaming(&at)?;
  let diagnostic = std::str::from_utf8(&done.stderr)?;

  assert!(
    !done.status.success(),
    "the rename finished as though it had swept a tree git never listed"
  );
  assert!(
    diagnostic.contains("nothing was renamed"),
    "the rename did not say why it stopped: {diagnostic}"
  );

  let notes = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(at.join("notes.txt")),
  )?;

  assert_eq!(notes, "the console-lamp is on\n");

  Ok(())
}

#[test]
fn a_checkout_is_swept() -> Result<(), Failure> {
  let at = tree("rename-checkout")?;

  for asked in [
    vec!["init", "--quiet"],
    vec!["add", "desktop.conf", "notes.txt"],
  ] {
    let Ok(mut git) = Program::Git.command();
    let done = console_program_lifetime::Effect::run(
      console_program_lifetime::capture_output(),
      git.arg("-C").arg(&at).args(asked),
    )?;

    assert!(
      done.status.success(),
      "git: {:?}",
      std::str::from_utf8(&done.stderr)
    );
  }

  let done = renaming(&at)?;

  assert!(
    done.status.success(),
    "the rename failed: {:?}",
    std::str::from_utf8(&done.stderr)
  );

  let notes = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(at.join("notes.txt")),
  )?;

  assert_eq!(notes, "the console-light is on\n");

  Ok(())
}
