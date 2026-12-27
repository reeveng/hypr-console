//! Console's interactive desktop setup and its fixed administrator operations.
#![forbid(unsafe_code)]

use console_core_atomic_writes::{LocalFiles, filesystem as fs};
use console_core_external_programs::Program;
use console_core_initialization_files as ini;
use console_core_internal_programs::InternalProgram;
use console_core_iteration::reject::*;
use console_core_places::{LocalPlaces, Locations};
use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_program_lifetime::{Effect, capture_output, wait_for_exit};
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

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PATTERN: &str = "login-pattern";
const STATE: &str = ".local/state/console-setup";
const HELP: &str = "console-setup [--status | --menu | --first-run | --desktop | --undo |
  --login | --restore-login | --restore-host delay|watches|zram ... |
  --browser-engines webkit|servo|chromium ...]";

struct Account {
  uid: u32,
  name: String,
  home: PathBuf,
  release: PathBuf,
}

impl Account {
  fn config(&self) -> PathBuf {
    let Ok(path) = console_core_places::Base::Configuration.application_under(&self.home);
    path
  }
}

fn require(condition: bool, message: impl Into<String>) -> Result<()> {
  condition.then_some(()).ok_or_else(|| message.into().into())
}

fn release() -> PathBuf {
  let base = PathBuf::from("/etc/console");
  match file(&base.join(".release/desktop.conf")) {
    true => base.join(".release"),
    false => base,
  }
}

fn program(tool: Program) -> Command {
  let Ok(mut command) = tool.command_from(Path::new("/usr/bin"));
  let Ok(uid) = LocalPlaces.user_id();
  match uid {
    0 => {
      command
        .env_clear()
        .env("PATH", "/usr/bin:/usr/sbin")
        .env("LC_ALL", "C")
        .current_dir("/");
      let Ok(()) = console_core_places::set_home(&mut command, Path::new("/root"));
    }
    _ => {}
  }
  command
}

fn checked(command: &mut Command) -> Result<()> {
  let status = wait_for_exit().run(command)?;
  require(
    status.success(),
    format!("{:?} exited with {status}", command.get_program()),
  )
}

fn output(command: &mut Command) -> Result<String> {
  let reply = capture_output().run(command)?;
  require(
    reply.status.success(),
    String::from_utf8_lossy(&reply.stderr),
  )?;
  Ok(String::from_utf8(reply.stdout)?.trim().to_owned())
}

fn account(uid: u32) -> Result<Account> {
  require(uid != 0, "Use a desktop account")?;
  let record = output(program(Program::Getent).args(["passwd", &uid.to_string()]))?;
  let fields: Vec<_> = record.split(':').collect();
  let (name, home) = match fields.as_slice() {
    [name, _, number, _, _, home, _] if number.parse::<u32>()? == uid => {
      (*name, PathBuf::from(home))
    }
    _ => return Err("Unknown desktop user".into()),
  };
  require(
    matches!(name.as_bytes().first(), Some(b'a'..=b'z' | b'_'))
      && name
        .bytes()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
      && home == Path::new("/home").join(name),
    "Unexpected desktop account or home",
  )?;
  Ok(Account {
    uid,
    name: name.to_owned(),
    home,
    release: release(),
  })
}

fn confirm(question: &str, suggested: bool) -> Result<bool> {
  let hint = match suggested {
    true => "Y/n",
    false => "y/N",
  };
  loop {
    print!("{question} [{hint}] ");
    io::stdout().flush()?;
    let mut line = String::new();
    require(io::stdin().read_line(&mut line)? != 0, "Input closed")?;
    match line.trim().to_ascii_lowercase().as_str() {
      "" => return Ok(suggested),
      "yes" | "y" => return Ok(true),
      "no" | "n" => return Ok(false),
      _ => println!("Please enter y or n."),
    }
  }
}

fn admin(action: &str, names: &[String]) -> Result<()> {
  let Ok(binary) = InternalProgram::Setup.path();
  checked(program(Program::Sudo).args([binary, action]).args(names))
}

fn privileged(action: &str, names: &[String]) -> Result<()> {
  match (action, names) {
    ("--apply-host" | "--restore-host", [_, ..]) => {
      host::change(names, action == "--restore-host")
    }
    ("--restore-login", []) => login::restore(),
    ("--apply-login", []) => {
      let Ok(caller) = LocalPlaces.variable_text("SUDO_UID");
      let uid = caller
        .ok_or("Run console-setup --login as your desktop user")?
        .parse()?;
      login::install(&account(uid)?)
    }
    _ => Err("Run Console Setup as your desktop account. It requests sudo when needed.".into()),
  }
}

fn run(action: &str, names: &[String]) -> Result<()> {
  let Ok(uid) = LocalPlaces.user_id();
  match (action, names, uid) {
    ("--help" | "-h", [], _) => {
      println!("{HELP}");
      return Ok(());
    }
    (_, _, 0) => return privileged(action, names),
    _ => {}
  }
  let user = account(uid)?;
  let Ok(home) = LocalPlaces::run(console_core_places::home());
  require(
    home.as_ref() == Some(&user.home),
    "Unexpected home directory",
  )?;
  match (action, names) {
    ("--status", []) => menu::status(&user).map(drop),
    ("--first-run" | "--menu" | "", []) => menu::checklist(&user, action == "--first-run"),
    ("--desktop", []) => match menu::handheld() {
      true => desktop::apply(&user, &["services", "launchers"]),
      false => desktop::apply(&user, &menu::DESKTOP),
    },
    ("--undo", []) => desktop::undo(&user),
    ("--login", []) => login::preview(&user),
    ("--restore-login", []) => admin(action, names),
    ("--restore-host", [_, ..]) => {
      host::validate(names)?;
      admin(action, names)
    }
    ("--browser-engines", [_, ..]) => menu::install_engines(&user, names),
    _ => Err(HELP.into()),
  }
}

fn main() -> ExitCode {
  let args: Vec<_> = std::env::args().skip(1).collect();
  let (action, names) = match args.split_first() {
    Some((first, rest)) => (first.as_str(), rest),
    None => ("", &[][..]),
  };
  let result = match run(action, names) {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("Console Setup stopped. {error}");
      ExitCode::FAILURE
    }
  };
  match (action, io::stdin().is_terminal()) {
    ("--menu" | "--first-run", true) => {
      println!("Press Enter to close.");
      let _reply = io::stdin().read_line(&mut String::new());
    }
    _ => {}
  }
  result
}

#[cfg(test)]
mod tests {
  use super::*;
  pub(super) fn scratch() -> Result<fs::TemporaryPath> {
    let path =
      LocalTemporaryDirectories::run(console_core_temporary_directories::private("setup-test"))?;
    let Ok(tree) =
      fs::TemporaryPath::directory(path, |at, error| eprintln!("{} — {error}", at.display()));
    Ok(tree)
  }
  pub(super) fn user(tree: &Path) -> Account {
    Account {
      uid: 1000,
      name: "example".into(),
      home: tree.join("home"),
      release: Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    }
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
