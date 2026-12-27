//! Exercise the real launcher with its own owner state, never the developer's
//! decisions. Only the namespace check requires a Linux host with Bubblewrap.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_core_atomic_writes::filesystem::{self, TemporaryPath};
use console_core_atomic_writes::{LocalFiles, whole};
use console_core_external_programs::{LocalPrograms, Programs, command_for};
use console_core_places::{LocalPlaces, Locations};
use console_core_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system::{
  Effect,
  files::access::{self, Decision, Permission, Rule},
};

fn fixture() -> io::Result<TemporaryPath> {
  let path =
    LocalTemporaryDirectories::run(private("restricted-commands")).map_err(io::Error::other)?;
  let Ok(root) = TemporaryPath::directory(path, |_, fault| {
    console_core_logging::warn!("cleaning up restricted command test: {fault}");
  });
  Ok(root)
}

fn isolated(root: &Path) -> io::Result<Command> {
  let test = std::env::current_exe()?;
  let Ok(mut child) = command_for(test);
  child
    .env_clear()
    .env("HOME", root)
    .env("XDG_RUNTIME_DIR", root.join("runtime"))
    .env("TMPDIR", root)
    .env("PATH", "/usr/bin")
    .current_dir(root)
    .args(["--exact", "owner_decisions", "--ignored", "--nocapture"]);
  Ok(child)
}

#[test]
fn the_two_views_and_lifetimes_match() -> io::Result<()> {
  let root = fixture()?;
  let mut child = isolated(&root)?;
  child.env("CONSOLE_ACCESS_TEST", "policy");
  check(child)?;
  root.remove()
}

#[test]
#[ignore = "requires Linux user namespaces and Bubblewrap"]
fn the_restricted_shell_cannot_read_the_owners_secrets() -> io::Result<()> {
  let root = fixture()?;
  let mut child = isolated(&root)?;
  child.env("CONSOLE_ACCESS_TEST", "shell");
  check(child)?;
  root.remove()
}

#[test]
#[ignore = "only run as the child of an isolated fixture"]
fn owner_decisions() -> io::Result<()> {
  let Ok(mode) = LocalPlaces.variable_text("CONSOLE_ACCESS_TEST");

  match mode {
    Some(selected) => exercise(&selected),
    None => Ok(()),
  }
}

fn exercise(selected: &str) -> io::Result<()> {
  let root = isolated_root()?;
  let folder = root.join("project");
  prepare_rules(&folder)?;

  let result = match selected {
    "shell" => check_shell(&folder),
    "policy" => Ok(()),
    _ => Err(io::Error::from(io::ErrorKind::InvalidInput)),
  };

  result.and_then(|()| expire_session(&root))
}

fn prepare_rules(folder: &Path) -> io::Result<()> {
  LocalFiles::run(filesystem::create_directory(folder))?;
  refused(folder, "read")?;
  refused(folder, "edit")?;
  grant()?;
  check_order(folder)?;
  deny_nested(folder)
}

fn expire_session(root: &Path) -> io::Result<()> {
  LocalFiles::run(filesystem::rename(
    root.join("runtime"),
    root.join("old-runtime"),
  ))?;
  check_expiration(&root.join("project"))
}

fn isolated_root() -> io::Result<PathBuf> {
  let root = LocalFiles::run(filesystem::canonicalize("."))?;
  let Ok(home) = LocalPlaces.variable("HOME");
  let Ok(state) = LocalPlaces.variable("XDG_STATE_HOME");
  let name = root.file_name().and_then(|name| name.to_str());

  (name.is_some_and(|leaf| leaf.starts_with("console-restricted-commands-"))
    && home.as_deref() == Some(root.as_os_str())
    && state.is_none())
  .then_some(root)
  .ok_or_else(|| io::Error::other("expected an isolated owner directory"))
}

fn check(mut command: Command) -> io::Result<()> {
  let result = LocalPrograms.capture(&mut command)?;
  let error = String::from_utf8(result.stderr).map_err(io::Error::other)?;
  result
    .status
    .success()
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("launcher exited with {}: {error}", result.status)))
}

fn launcher() -> io::Result<Command> {
  let Ok(command) = command_for(env!("CARGO_BIN_EXE_console-security"));
  Ok(command)
}

const BASH: &str = "/usr/bin/bash";

fn restricted(folder: &Path, right: &str, script: &[&str]) -> io::Result<Command> {
  let mut child = launcher()?;
  child
    .args(["run", right])
    .arg(folder)
    .arg(BASH)
    .args(script)
    .env("PRIVATE_TEST_VALUE", "must not survive");
  Ok(child)
}

fn refused(folder: &Path, right: &str) -> io::Result<()> {
  let mut command = restricted(folder, right, &["-c", "exit 42"])?;
  let result = LocalPrograms.capture(&mut command)?;
  (result.status.code() == Some(1))
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("expected {right} refusal, got {}", result.status)))
}

fn rule(rules: &[Rule], permission: Permission) -> io::Result<&Rule> {
  rules
    .iter()
    .find(|item| item.permission == permission)
    .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
}

fn grant() -> io::Result<()> {
  let rules = access::list().run(&mut ())?;
  (rules.len() == 2)
    .then_some(())
    .ok_or_else(|| io::Error::other("expected read and edit rules"))?;
  let read = rule(&rules, Permission::Read)?;
  let edit = rule(&rules, Permission::Edit)?;
  grant_once(read)?;
  access::change(edit, Decision::Session).run(&mut ())
}

fn grant_once(read: &Rule) -> io::Result<()> {
  access::change(read, Decision::Once).run(&mut ())?;

  match access::change(read, Decision::Allow).run(&mut ()) {
    Ok(()) => Err(io::Error::other("accepted an outdated read rule")),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn check_order(folder: &Path) -> io::Result<()> {
  for (order, prefix) in [("application", Path::new(BASH)), ("folder", folder)] {
    let mut child = launcher()?;
    child.args(["permissions", order]);
    let view = LocalPrograms.capture(&mut child)?;
    let lines = String::from_utf8(view.stdout).map_err(io::Error::other)?;
    check_view(&lines, prefix)?;
  }

  Ok(())
}

fn check_view(lines: &str, first: &Path) -> io::Result<()> {
  let prefix = first.to_str().ok_or(io::ErrorKind::InvalidData)?;
  (lines.starts_with(prefix) && lines.contains("This session") && lines.contains("Next launch"))
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("unexpected permissions view for {prefix}: {lines}")))
}

fn deny_nested(folder: &Path) -> io::Result<()> {
  let denied = folder.join("denied");
  LocalFiles::run(filesystem::create_directory(&denied))?;
  LocalFiles::run(whole(&denied.join("report"), b"private")).map_err(io::Error::other)?;
  let program = Path::new(BASH);
  let admission = access::request(program, &denied, Permission::Read).run(&mut ())?;
  matches!(admission, access::Admission::Review)
    .then_some(())
    .ok_or_else(|| io::Error::other("nested read did not require review"))?;
  deny_folder(&denied)
}

fn deny_folder(denied: &Path) -> io::Result<()> {
  let updated = access::list().run(&mut ())?;
  let nested = updated
    .iter()
    .find(|item| Path::new(&item.folder) == denied)
    .ok_or(io::ErrorKind::NotFound)?;
  access::change(nested, Decision::Deny).run(&mut ())?;
  expect_denied(denied)
}

fn expect_denied(folder: &Path) -> io::Result<()> {
  let denied = access::request(Path::new(BASH), folder, Permission::Edit).run(&mut ())?;
  matches!(denied, access::Admission::Denied)
    .then_some(())
    .ok_or_else(|| io::Error::other("a denied folder allowed editing"))
}

fn prepare_shell(folder: &Path) -> io::Result<()> {
  let secret = folder.join(".env");
  LocalFiles::run(whole(&folder.join("report"), b"visible")).map_err(io::Error::other)?;
  LocalFiles::run(whole(&secret, b"private")).map_err(io::Error::other)?;
  LocalFiles::run(filesystem::symbolic_link(".env", folder.join("alias")))?;
  LocalFiles::run(filesystem::hard_link(secret, folder.join("backup")))
}

fn check_shell(folder: &Path) -> io::Result<()> {
  const EDIT: &str = "echo changed > report && test ! -e .env && test ! -e denied";
  prepare_shell(folder)?;
  check_read_only(folder)?;
  let edit = restricted(folder, "edit", &["-c", EDIT])?;
  check(edit)?;
  check_report(folder, "changed\n")
}

fn check_read_only(folder: &Path) -> io::Result<()> {
  const READ: &str = r#"set -eu
        test "$(cat report)" = visible
        test -z "${PRIVATE_TEST_VALUE:-}"
        test ! -e .env
        test ! -e alias
        test ! -e backup
        test ! -e denied
        /usr/bin/bash -c 'test ! -e .env'
        ! echo changed > report
      "#;
  let read = restricted(folder, "read", &["-c", READ])?;
  check(read)?;
  check_report(folder, "visible")?;
  refused(folder, "read")
}

fn check_report(folder: &Path, expected: &str) -> io::Result<()> {
  let report = LocalFiles::run(filesystem::read_text(folder.join("report")))?;
  (report == expected)
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("expected {expected:?}, read {report:?}")))
}

fn check_expiration(folder: &Path) -> io::Result<()> {
  refused(folder, "edit")?;
  let current = access::list().run(&mut ())?;
  let editor = rule(&current, Permission::Edit)?;
  (editor.decision == Decision::Ask)
    .then_some(())
    .ok_or_else(|| io::Error::other("edit permission survived the session"))?;
  check_revocation(folder, &current, editor)
}

fn check_revocation(folder: &Path, current: &[Rule], editor: &Rule) -> io::Result<()> {
  let existing = current
    .iter()
    .find(|item| item.permission == Permission::Read && Path::new(&item.folder) == folder)
    .ok_or(io::ErrorKind::NotFound)?;
  access::change(editor, Decision::Allow).run(&mut ())?;
  access::change(existing, Decision::Deny).run(&mut ())?;
  expect_denied(folder)?;
  clear_rules()
}

fn clear_rules() -> io::Result<()> {
  access::revoke_all().run(&mut ())?;
  let remaining = access::list().run(&mut ())?;
  remaining
    .is_empty()
    .then_some(())
    .ok_or_else(|| io::Error::other("rules survived revocation"))
}
