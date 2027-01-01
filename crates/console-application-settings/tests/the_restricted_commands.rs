//! Exercise the real launcher with its own owner state, never the developer's
//! decisions. Only the namespace check requires a Linux host with Bubblewrap.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_operating_system_atomic_writes::filesystem::{self, TemporaryPath};
use console_operating_system_atomic_writes::{LocalFiles, whole};
use console_device_external_programs::{LocalPrograms, Programs, command_for};
use console_device_internal_programs::{LocalInternalPrograms, current_command};
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use console_operating_system::{
  Effect,
  files::access::{self, Admission, Decision, Network, Permission, Rule, Scope},
  unix_stream::{self, LocalSocket},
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
  let mut child = LocalInternalPrograms::run(current_command())?;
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
  use std::io::Write;
  let root = fixture()?;
  let mut child = isolated(&root)?;
  child.env("CONSOLE_ACCESS_TEST", "shell");
  check(child)?;
  root.remove()?;
  let report = r#"{"schema":1,"suite":"disposable","passed":["freshHome","freshWorkspace","offline","approvedLoopback","oneTimeGrant","displaySocketOnly"]}"#;
  writeln!(io::stdout().lock(), "CONSOLE_PRIVACY_REPORT {report}")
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
    "shell" => check_shell(&folder).and_then(|()| disposable_shell(&root)),
    "policy" => network_decisions(&folder),
    _ => Err(io::Error::from(io::ErrorKind::InvalidInput)),
  };

  result.and_then(|()| expire_session(&root))
}

fn network_decisions(folder: &Path) -> io::Result<()> {
  check_once()?;
  deny_network(folder)?;
  revoke_network()?;
  check_session()
}

fn online() -> io::Result<Admission> {
  access::disposable(Path::new(BASH), Network::Online).run(&mut ())
}

fn require_review(admission: Admission) -> io::Result<()> {
  match admission {
    Admission::Review => Ok(()),
    Admission::Approved(_) | Admission::Denied => {
      Err(io::Error::other("expected network review"))
    }
  }
}

fn require_approval(admission: Admission) -> io::Result<()> {
  match admission {
    Admission::Approved(_) => Ok(()),
    Admission::Review | Admission::Denied => Err(io::Error::other("expected network approval")),
  }
}

fn change_network(decision: Decision) -> io::Result<()> {
  let current = access::list().run(&mut ())?;
  let network = rule(&current, Permission::Network)?;

  match decision {
    Decision::Once => grant_once(network),
    Decision::Session | Decision::Deny | Decision::Allow | Decision::Ask => {
      access::change(network, decision).run(&mut ())
    }
  }
}

fn check_once() -> io::Result<()> {
  online().and_then(require_review)?;
  change_network(Decision::Once)?;
  access::disposable(Path::new("/usr/bin/true"), Network::Online)
    .run(&mut ())
    .and_then(require_review)?;
  access::disposable(Path::new(BASH), Network::Offline)
    .run(&mut ())
    .and_then(require_approval)?;
  online().and_then(require_approval)?;
  online().and_then(require_review)
}

fn deny_network(folder: &Path) -> io::Result<()> {
  change_network(Decision::Deny)?;
  let denied = online()?;
  matches!(denied, Admission::Denied)
    .then_some(())
    .ok_or_else(|| io::Error::other("network denial was ignored"))?;
  let invalid = access::request(Path::new(BASH), folder, Permission::Network).run(&mut ());

  matches!(invalid, Err(fault) if fault.kind() == io::ErrorKind::InvalidInput)
    .then_some(())
    .ok_or_else(|| io::Error::other("expected a folder request to reject network permission"))
}

fn revoke_network() -> io::Result<()> {
  access::revoke(Scope::Network).run(&mut ())?;
  let folders = access::list().run(&mut ())?;
  folders
    .iter()
    .all(|item| item.scope() == Ok(Scope::Folders))
    .then_some(())
    .ok_or_else(|| io::Error::other("network rule survived revocation"))?;
  let editor = rule(&folders, Permission::Edit)?;

  (editor.decision == Decision::Session)
    .then_some(())
    .ok_or_else(|| io::Error::other("network revocation changed the edit grant"))
}

fn check_session() -> io::Result<()> {
  online().and_then(require_review)?;
  change_network(Decision::Session)?;

  for _ in 0..2 {
    online().and_then(require_approval)?;
  }

  Ok(())
}

fn disposable_command(network: Network, script: &str) -> io::Result<Command> {
  let mut command = launcher()?;
  let mode = match network {
    Network::Offline => "offline",
    Network::Online => "online",
  };
  command
    .args(["disposable", mode, BASH, "-ec", script])
    .env("PRIVATE_TEST_VALUE", "must not survive");
  Ok(command)
}

fn disposable_shell(root: &Path) -> io::Result<()> {
  let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
  listener.set_nonblocking(true)?;
  let address = listener.local_addr()?;
  let port = address.port().to_string();
  check_offline(&listener, &port)?;
  check_online(&listener, &port)?;
  check_display(root)
}

fn check_offline(listener: &std::net::TcpListener, port: &str) -> io::Result<()> {
  const CHECK: &str = r#"
    test "$HOME" = /home/app
    test "$PWD" = /work
    test -z "${PRIVATE_TEST_VALUE:-}${WAYLAND_DISPLAY:-}${DBUS_SESSION_BUS_ADDRESS:-}"
    test ! -e "$HOME/marker"
    test ! -e /work/marker
    test ! -e /work/report
    echo state > "$HOME/marker"
    echo state > /work/marker
    if exec 3<>/dev/tcp/127.0.0.1/$1; then exit 29; fi
  "#;

  for _ in 0..2 {
    let mut command = disposable_command(Network::Offline, CHECK)?;
    command.args(["probe", port]);
    check(command)?;
  }

  match listener.accept() {
    Ok(_) => Err(io::Error::other("offline shell reached loopback")),
    Err(fault) => (fault.kind() == io::ErrorKind::WouldBlock)
      .then_some(())
      .ok_or(fault),
  }
}

fn refused_online() -> io::Result<()> {
  let mut denied = disposable_command(Network::Online, "exit 42")?;
  let result = LocalPrograms.capture(&mut denied)?;
  (result.status.code() == Some(1))
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("expected online refusal, got {}", result.status)))
}

fn check_online(listener: &std::net::TcpListener, port: &str) -> io::Result<()> {
  refused_online()?;
  let mut permitted = check_permitted()?;
  permitted.args(["probe", port]);
  check(permitted)?;
  let (_connection, peer) = listener.accept()?;
  peer
    .ip()
    .is_loopback()
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("expected loopback peer, got {peer}")))?;
  refused_online()
}

fn check_permitted() -> io::Result<Command> {
  change_network(Decision::Once)?;
  disposable_command(Network::Online, "exec 3<>/dev/tcp/127.0.0.1/$1")
}

fn check_display(root: &Path) -> io::Result<()> {
  let runtime = root.join("runtime");
  let _display = LocalSocket::run(unix_stream::bind(runtime.join("wayland-test")))?;
  let _other = LocalSocket::run(unix_stream::bind(runtime.join("not-shared")))?;
  let mut window = launcher()?;
  window.env("WAYLAND_DISPLAY", "wayland-test").args([
    "disposable",
    "offline",
    "--wayland",
    BASH,
    "-ec",
    r#"test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" && test ! -e "$XDG_RUNTIME_DIR/not-shared""#,
  ]);
  check(window)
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

  (
    name.is_some_and(|leaf| leaf.starts_with("console-restricted-commands-")),
    home.as_deref(),
    state.as_deref(),
  )
    .eq(&(true, Some(root.as_os_str()), None))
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
  [
    lines.starts_with(prefix),
    lines.contains("This session"),
    lines.contains("Next launch"),
  ]
  .into_iter()
  .all(std::convert::identity)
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
  let editor = check_editor(&current)?;
  (editor.decision == Decision::Ask)
    .then_some(())
    .ok_or_else(|| io::Error::other("edit permission survived the session"))?;
  check_revocation(folder, &current, editor)
}

fn check_editor(current: &std::vec::Vec<Rule>) -> io::Result<&Rule> {
  let network = rule(current, Permission::Network)?;
  (network.decision == Decision::Ask)
    .then_some(())
    .ok_or_else(|| io::Error::other("network permission survived the session"))?;
  rule(current, Permission::Edit)
}

fn check_revocation(folder: &Path, current: &[Rule], editor: &Rule) -> io::Result<()> {
  let existing = current
    .iter()
    .find(|item| (item.permission, Path::new(&item.folder)) == (Permission::Read, folder))
    .ok_or(io::ErrorKind::NotFound)?;
  access::change(editor, Decision::Allow).run(&mut ())?;
  access::change(existing, Decision::Deny).run(&mut ())?;
  expect_denied(folder)?;
  revoke_folders(current)
}

fn revoke_folders(current: &[Rule]) -> io::Result<()> {
  access::revoke(Scope::Folders).run(&mut ())?;
  let remaining = access::list().run(&mut ())?;
  let network = rule(current, Permission::Network)?;
  (remaining.as_slice() == std::slice::from_ref(network))
    .then_some(())
    .ok_or_else(|| io::Error::other("expected only the original network rule"))?;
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
