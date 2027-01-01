//! Console's interactive desktop setup and its fixed administrator operations.
#![forbid(unsafe_code)]

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::{Equality, Membership};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalProgram;
use console_core_iteration::Emptiness;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_program_lifetime::{Effect, capture_output, wait_for_exit};
use console_operating_system_relative_paths::RelativePath;
use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod desktop;
mod host;
mod login;
mod menu;
mod storage;

use storage::*;

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;
const PATTERN: &str = "login-pattern";
const HELP: &str = "console-setup [--status | --menu | --first-run | --desktop | --undo |
  --login | --restore-login | --restore-host delay|watches|zram ... |
  --browser-engines webkit|servo|chromium ...]";

struct Account {
  uid: u32,
  name: String,
  home: PathBuf,
  release: PathBuf,
  config: PathBuf,
}

impl Account {
  fn setup_state(&self) -> Result<PathBuf, Never> {
    console_device_preferences::setup::state(&self.home)
  }
}

trait Requirement {
  fn require(self, message: impl Into<String>) -> Result<()>;
}

impl Requirement for bool {
  fn require(self, message: impl Into<String>) -> Result<()> {
    self.then_some(()).ok_or_else(|| {
      Box::<dyn std::error::Error>::from(
        <_ as ::core::convert::Into<::std::string::String>>::into(message),
      )
    })
  }
}

fn release() -> Result<PathBuf, Never> {
  let base = PathBuf::from("/etc/console");
  let Ok(manifest) = file(&base.join(".release/desktop.conf"));

  Ok(match manifest {
    Presence::Present => base.join(".release"),
    Presence::Absent => base,
  })
}

fn program(tool: Program) -> Result<Command, Never> {
  let Ok(mut command) = tool.command_from(Path::new("/usr/bin"));
  let Ok(uid) = LocalPlaces.user_id();

  match uid {
    0 => {
      command
        .env_clear()
        .env("PATH", "/usr/bin:/usr/sbin")
        .env("LC_ALL", "C")
        .current_dir("/");
      let Ok(()) = console_device_locations::set_home(&mut command, Path::new("/root"));
    }
    _ => {}
  }

  Ok(command)
}

fn checked(command: &mut Command) -> Result<()> {
  let status = wait_for_exit().run(command)?;
  status
    .success()
    .require(format!("{:?} exited with {status}", command.get_program()))
}

fn output(command: &mut Command) -> Result<String> {
  let reply = capture_output().run(command)?;
  let stderr = String::from_utf8(reply.stderr)?;
  reply.status.success().require(stderr)?;
  let stdout = String::from_utf8(reply.stdout)?;
  Ok(stdout.trim().to_owned())
}

fn identity(uid: u32) -> Result<(String, PathBuf)> {
  (uid != 0).require("Use a desktop account")?;
  let Ok(mut lookup) = program(Program::Getent);
  let record = output(lookup.args(["passwd", &uid.to_string()]))?;
  parse_identity(&record, uid)
}

fn parse_identity(record: &str, uid: u32) -> Result<(String, PathBuf)> {
  let fields: Vec<_> = record.split(':').collect();

  let (name, number, home) = match fields.as_slice() {
    [name, _, number, _, _, home, _] => (*name, *number, *home),
    _ => return Err(Box::<dyn std::error::Error>::from("Unknown desktop user")),
  };

  let actual = number.parse::<u32>()?;
  (actual == uid).require("Unexpected desktop account")?;
  Ok((String::from(name), PathBuf::from(home)))
}

fn validate_name(name: &str) -> Result<()> {
  matches!(name.as_bytes().first(), Some(b'a'..=b'z' | b'_'))
    .require("Unexpected desktop account")?;
  name
    .bytes()
    .all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    .require("Unexpected desktop account")
}

fn account(uid: u32) -> Result<Account> {
  let (name, home) = identity(uid)?;
  validate_name(&name)?;
  let folder = RelativePath::new(Path::new(&name))?;
  (home == Path::new("/home").join(folder)).require("Unexpected home directory")?;
  let Ok(release) = release();
  let Ok(config) = console_device_locations::Base::Configuration.application_under(&home);
  Ok(Account {
    uid,
    name,
    home,
    release,
    config,
  })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
  Yes,
  No,
}

impl From<bool> for Choice {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn prompt(question: &str, suggested: Choice) -> Result<()> {
  let hint = match suggested {
    Choice::Yes => "Y/n",
    Choice::No => "y/N",
  };
  print!("{question} [{hint}] ");
  io::stdout().flush()?;
  Ok(())
}

fn answer(line: &str, suggested: Choice) -> Result<Option<Choice>, Never> {
  Ok(match line.trim().to_ascii_lowercase().as_str() {
    "" => Some(suggested),
    "yes" | "y" => Some(Choice::Yes),
    "no" | "n" => Some(Choice::No),
    _ => None,
  })
}

fn confirm(question: &str, suggested: Choice) -> Result<Choice> {
  prompt(question, suggested)?;
  read_choice(suggested)
}

fn read_choice(suggested: Choice) -> Result<Choice> {
  let Ok(lines) = console_core_bounded_reads::text_lines(io::stdin().lock(), 256);

  for input in lines {
    let reply = read_answer(input, suggested)?;

    match reply {
      Some(choice) => return Ok(choice),
      None => prompt("Please enter y or n.", suggested)?,
    }
  }

  Err(Box::<dyn std::error::Error>::from("Input closed"))
}

fn read_answer(input: io::Result<String>, suggested: Choice) -> Result<Option<Choice>> {
  let line = input?;
  let Ok(reply) = answer(&line, suggested);
  Ok(reply)
}

fn admin(action: &str, names: &[String]) -> Result<()> {
  let Ok(binary) = InternalProgram::Setup.path();
  let Ok(mut sudo) = program(Program::Sudo);
  checked(sudo.args([binary, action]).args(names))
}

fn install_login() -> Result<()> {
  let Ok(caller) = LocalPlaces.variable_text("SUDO_UID");
  let number = caller.ok_or("Run console-setup --login as your desktop user")?;
  let uid = number.parse()?;
  let user = account(uid)?;
  login::install(&user)
}

mod administration {
  use super::{LocalPlaces, Locations, Result, host, install_login, login};

  pub(super) enum Caller<'a> {
    Desktop(u32),
    Administrator(SetupGrant<'a>),
  }

  pub(super) struct SetupGrant<'a>(Change<'a>);

  enum Change<'a> {
    Host(host::Operation, &'a [String]),
    RestoreLogin,
    InstallLogin,
  }

  pub(super) fn caller<'a>(action: &str, names: &'a [String]) -> Result<Caller<'a>> {
    let Ok(uid) = LocalPlaces.user_id();
    classify(uid, action, names)
  }

  fn classify<'a>(uid: u32, action: &str, names: &'a [String]) -> Result<Caller<'a>> {
    match uid {
      0 => administrator(action, names),
      1.. => Ok(Caller::Desktop(uid)),
    }
  }

  fn administrator<'a>(action: &str, names: &'a [String]) -> Result<Caller<'a>> {
    let change = match (action, names) {
      ("--apply-host", [_, ..]) => Change::Host(host::Operation::Apply, names),
      ("--restore-host", [_, ..]) => Change::Host(host::Operation::Restore, names),
      ("--restore-login", []) => Change::RestoreLogin,
      ("--apply-login", []) => Change::InstallLogin,
      (_, _) => {
        return Err(Box::<dyn std::error::Error>::from(
          "Run Console Setup as your desktop account. It requests sudo when needed.",
        ));
      }
    };

    Ok(Caller::Administrator(SetupGrant(change)))
  }

  pub(super) fn privileged(grant: SetupGrant<'_>) -> Result<()> {
    match grant.0 {
      Change::Host(operation, names) => host::change(names, operation),
      Change::RestoreLogin => login::restore(),
      Change::InstallLogin => install_login(),
    }
  }

  #[cfg(test)]
  mod tests {
    use super::*;

    #[test]
    fn only_a_root_invocation_with_the_right_arguments_gets_a_grant() {
      let names = [String::from("delay")];
      assert!(matches!(
        classify(1000, "--apply-host", &names),
        Ok(Caller::Desktop(1000))
      ));
      assert!(matches!(
        classify(0, "--apply-host", &names),
        Ok(Caller::Administrator(_))
      ));

      let empty: &[String] = &[];

      for (action, arguments) in [
        ("--apply-host", empty),
        ("--apply-login", names.as_slice()),
        ("--undo", empty),
      ] {
        assert!(
          matches!(classify(0, action, arguments), Err(fault) if fault.to_string().contains("desktop account"))
        );
      }
    }
  }
}

fn configure(user: &Account, action: &str) -> Result<()> {
  match action {
    "--status" => menu::status(user).map(drop),
    "--first-run" => menu::checklist(user, menu::Visit::First),
    "--menu" | "" => menu::checklist(user, menu::Visit::Manual),
    "--desktop" => menu::apply_desktop(user),
    _ => Err(Box::<dyn std::error::Error>::from(HELP)),
  }
}

fn restore_presets(names: &[String]) -> Result<()> {
  host::validate(names)?;
  admin("--restore-host", names)
}

fn desktop_command(user: &Account, action: &str, names: &[String]) -> Result<()> {
  match (action, names) {
    ("--undo", []) => desktop::undo(user),
    ("--login", []) => login::preview(user),
    ("--restore-login", []) => admin(action, names),
    (_, []) => configure(user, action),
    (_, [_, ..]) => named_command(user, action, names),
  }
}

fn named_command(user: &Account, action: &str, names: &[String]) -> Result<()> {
  match action {
    "--restore-host" => restore_presets(names),
    "--browser-engines" => menu::install_engines(user, names),
    _ => Err(Box::<dyn std::error::Error>::from(HELP)),
  }
}

fn run(action: &str, names: &[String]) -> Result<()> {
  match (action, names) {
    ("--help" | "-h", []) => {
      println!("{HELP}");
      return Ok(());
    }
    _ => {}
  }

  let caller = administration::caller(action, names)?;

  match caller {
    administration::Caller::Administrator(grant) => administration::privileged(grant),
    administration::Caller::Desktop(uid) => run_desktop(uid, action, names),
  }
}

fn run_desktop(uid: u32, action: &str, names: &[String]) -> Result<()> {
  let user = account(uid)?;
  let Ok(home) = LocalPlaces::run(console_device_locations::home());
  (home.as_ref() == Some(&user.home)).require("Unexpected home directory")?;
  desktop_command(&user, action, names)
}

fn pause(action: &str) -> Result<()> {
  match (action, io::stdin().is_terminal()) {
    ("--menu" | "--first-run", true) => {
      println!("Press Enter to close.");
      let Ok(mut lines) = console_core_bounded_reads::text_lines(io::stdin().lock(), 256);
      let _reply = lines.next().transpose()?;
    }
    _ => {}
  }

  Ok(())
}

fn main() -> ExitCode {
  let args: Vec<_> = std::env::args().skip(1).collect();
  let (action, names) = match args.split_first() {
    Some((first, rest)) => (first.as_str(), rest),
    None => ("", args.as_slice()),
  };
  let result = run(action, names);

  let code = match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("Console Setup stopped. {error}");
      ExitCode::FAILURE
    }
  };
  let _status = pause(action);
  code
}

#[cfg(test)]
mod tests {
  use super::*;

  pub(super) fn scratch() -> Result<filesystem::TemporaryPath> {
    let path =
      LocalTemporaryDirectories::run(console_operating_system_temporary_directories::private("setup-test"))?;
    let Ok(tree) = filesystem::TemporaryPath::directory(path, |at, error| {
      eprintln!("{} — {error}", at.display())
    });
    Ok(tree)
  }

  pub(super) fn user(tree: &Path) -> Result<Account, Never> {
    Ok(Account {
      config: tree.join("home/.config/console"),
      uid: 1000,
      name: String::from("example"),
      home: tree.join("home"),
      release: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(PathBuf::new, Path::to_path_buf),
    })
  }

  #[test]
  fn boot_confirmation_waits_for_the_login_manager() {
    let manager = include_str!("../../../files/etc/systemd/system/display-manager.service");

    for directive in [
      "Type=notify",
      "NotifyAccess=main",
      "TimeoutStartSec=30s",
      "OnFailure=console-recovery.service",
      "Wants=console-boot-complete.service",
    ] {
      assert!(manager.lines().any(|line| line == directive));
    }

    let complete =
      include_str!("../../../files/etc/systemd/system/console-boot-complete.service");
    assert!(complete.contains("Requires=display-manager.service"));
    assert!(complete.contains("After=display-manager.service"));
  }
}
