//! Package queries and transactions for the Arch package manager.
//! Both preview commands use the same private repository databases.

use console_core_time::Duration;
use std::io::{self, BufReader};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program, Programs};
use console_core_never::Never;
pub use console_operating_system::Effect;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};

pub mod applications;
mod progress;
pub mod upgrade;

pub use progress::PacmanOutput;

const PACKAGE_QUERY: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(30),
  stdout_bytes: 128 * 1024 * 1024,
  stderr_bytes: 1024 * 1024,
};

#[must_use]
pub fn system_upgrade_command() -> Result<Command, Never> {
  let Ok(mut command) = Program::Pacman.command_from(Path::new("/usr/bin"));
  command.args(["-Syu", "--noconfirm"]);

  Ok(command)
}

pub fn refresh_command(database: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::Pacman.command_from(Path::new("/usr/bin"));
  let Ok(()) = preview(&mut command, database);
  command.args(["-Sy", "--noconfirm"]);

  Ok(command)
}

pub fn pending_command(database: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::Pacman.command_from(Path::new("/usr/bin"));
  let Ok(()) = preview(&mut command, database);
  command.arg("-Qu");

  Ok(command)
}

fn preview(command: &mut Command, database: &Path) -> Result<(), Never> {
  command
    .env("LC_ALL", "C")
    .arg("--config")
    .arg(database.join("pacman.conf"))
    .arg("--dbpath")
    .arg(database)
    .args(["--logfile", "/dev/null"]);
  Ok(())
}

pub fn prune_cache_command() -> Result<Command, Never> {
  let Ok(mut command) = Program::Paccache.command_from(Path::new("/usr/bin"));
  command.args(["-r", "-k", "2"]);

  Ok(command)
}

pub trait PacmanService {
  type Programs: Programs;

  fn programs(&mut self) -> &mut Self::Programs;

  fn query_output(&mut self, command: &mut Command) -> io::Result<Output>;

  fn launch(&mut self, command: &mut Command) -> io::Result<BoundToParent>;

  fn status(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

pub struct LocalPacman(LocalPrograms);

impl Default for LocalPacman {
  fn default() -> Self {
    Self(LocalPrograms)
  }
}

impl LocalPacman {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl PacmanService for LocalPacman {
  type Programs = LocalPrograms;

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.0
  }

  fn query_output(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_command(PACKAGE_QUERY).run(command.stdin(Stdio::null()))
  }

  fn launch(&mut self, command: &mut Command) -> io::Result<BoundToParent> {
    alongside().run(command)
  }

  fn status(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed<Packages: PacmanService>() -> impl Effect<Vec<String>, Never, Packages> {
  move |pacman: &mut Packages| packages("-Qq", pacman)
}

#[must_use = "this effect does nothing until it is run"]
pub fn explicit<Packages: PacmanService>() -> impl Effect<Vec<String>, Never, Packages> {
  move |pacman: &mut Packages| packages("-Qeq", pacman)
}

#[must_use = "this effect does nothing until it is run"]
pub fn unmet_dependencies<Packages: PacmanService>(
  packages: &[&str],
) -> impl Effect<Vec<String>, io::Error, Packages> {
  move |pacman: &mut Packages| missing_dependencies(packages, pacman)
}

fn missing_dependencies<Packages: PacmanService>(
  packages: &[&str],
  pacman: &mut Packages,
) -> io::Result<Vec<String>> {
  match packages {
    [] => Ok(Vec::new()),
    [_, ..] => ask_unmet(packages, pacman),
  }
}

fn ask_unmet<Packages: PacmanService>(
  packages: &[&str],
  pacman: &mut Packages,
) -> io::Result<Vec<String>> {
  let Ok(mut command) = Program::Pacman.command();
  let answer = pacman.query_output(command.args(["-T", "--"]).args(packages))?;

  read_unmet(answer)
}

fn read_unmet(answer: Output) -> io::Result<Vec<String>> {
  match answer.status.code() {
    Some(0) => Ok(Vec::new()),
    Some(127) => missing_names(answer.stdout),
    Some(_) | None => Err(io::Error::other(format!(
      "pacman -T exited with {}",
      answer.status
    ))),
  }
}

fn missing_names(stdout: Vec<u8>) -> io::Result<Vec<String>> {
  let missing = String::from_utf8(stdout).map_err(io::Error::other)?;

  Ok(missing.split_whitespace().map(str::to_owned).collect())
}

fn install_packages<'a, State, Packages: PacmanService>(
  packages: impl IntoIterator<Item = &'a str>,
  state: &mut State,
  heard: impl Fn(&mut State, &str, PacmanOutput) -> Result<(), Never>,
  pacman: &mut Packages,
) -> Result<ExitStatus, io::Error> {
  let Ok(mut command) = Program::Pacman.command();
  command
    .args(["-S", "--needed", "--noconfirm"])
    .args(packages)
    .stdout(Stdio::piped());
  let mut child = pacman
    .launch(&mut command)
    .inspect_err(|fault| console_core_logging::error!("pacman: {fault}"))?;
  let Ok(output) = child.take_stdout();

  match output {
    Some(stdout) => {
      let _read = read_progress(stdout, state, heard)?;
    }
    None => {}
  }

  console_operating_system_waiting::clock::LiveClock::run(child.wait())
}

fn read_progress<State>(
  stdout: std::process::ChildStdout,
  state: &mut State,
  heard: impl Fn(&mut State, &str, PacmanOutput) -> Result<(), Never>,
) -> io::Result<()> {
  let reader = console_operating_system_processes::pipe::TimedReader::new(
    OwnedFd::from(stdout),
    console_operating_system::program_runtime::commands::COMMAND_BUDGET.time,
  )?;
  let Ok(lines) = console_core_bounded_reads::text_lines(BufReader::new(reader), 65_536);

  for read in lines {
    let line = read?;
    let Ok(event) = progress::parse_line(&line);
    let Ok(()) = heard(state, &line, event);
  }

  Ok(())
}

fn remove_package<Packages: PacmanService>(
  package: &str,
  pacman: &mut Packages,
) -> io::Result<Removal> {
  let names = installed_names(pacman)?;
  let Ok(found) = listed(SoughtPackage {
    names: &names,
    package,
  });

  match found {
    Some(installed_name) => delete_named(installed_name, pacman),
    None => Ok(Removal::Absent),
  }
}

fn installed_names(pacman: &mut impl PacmanService) -> io::Result<String> {
  let Ok(mut query) = Program::Pacman.command();
  let installed = pacman.query_output(query.arg("-Qq"))?;
  let _ready = (installed.status.success())
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("pacman -Qq exited with {}", installed.status)))?;
  let names = std::str::from_utf8(&installed.stdout).map_err(io::Error::other)?;

  Ok(names.to_owned())
}

struct SoughtPackage<'a> {
  names: &'a str,
  package: &'a str,
}

fn listed<'a>(sought: SoughtPackage<'a>) -> Result<Option<&'a str>, Never> {
  Ok(sought.names.lines().find(|name| *name == sought.package))
}

fn delete_named<Packages: PacmanService>(
  package: &str,
  pacman: &mut Packages,
) -> io::Result<Removal> {
  let Ok(mut command) = Program::Pacman.command();
  let removed = pacman.status(command.args(["-R", "--noconfirm", "--", package]))?;

  match removed.code() {
    Some(0) => Ok(Removal::Removed),
    Some(_) | None => Err(io::Error::other(format!("pacman -R exited with {removed}"))),
  }
}

fn ownership<Packages: PacmanService>(
  path: &Path,
  pacman: &mut Packages,
) -> Result<Ownership, Never> {
  let Ok(mut command) = Program::Pacman.command();
  let output = match pacman.query_output(command.env("LC_ALL", "C").arg("-Qoq").arg(path)) {
    Ok(output) => output,
    Err(_would_not_start) => return Ok(Ownership::Unknown),
  };

  read_query(&output)
}

enum OwnerText<'a> {
  Unknown,
  Read { stdout: &'a str, stderr: &'a str },
}

fn read_query(output: &Output) -> Result<Ownership, Never> {
  let Ok(text) = texts(output);

  match text {
    OwnerText::Unknown => Ok(Ownership::Unknown),
    OwnerText::Read { stdout, stderr } => classified(output, Said { stdout, stderr }),
  }
}

struct Said<'a> {
  stdout: &'a str,
  stderr: &'a str,
}

fn classified(output: &Output, said: Said<'_>) -> Result<Ownership, Never> {
  let query = match output.status.code() {
    Some(0) => Query::Succeeded,
    Some(_) | None => Query::Failed,
  };

  read_owner(QueryOutput {
    status: query,
    stdout: said.stdout,
    stderr: said.stderr,
  })
}

fn texts(output: &Output) -> Result<OwnerText<'_>, Never> {
  let stdout = match std::str::from_utf8(&output.stdout) {
    Ok(stdout) => stdout,
    Err(_invalid_text) => return Ok(OwnerText::Unknown),
  };
  let stderr = match std::str::from_utf8(&output.stderr) {
    Ok(text) => text,
    Err(fault) => {
      console_core_logging::warn!(
        "pacman returned invalid UTF-8 in its ownership diagnostic: {fault}"
      );

      ""
    }
  };

  Ok(OwnerText::Read { stdout, stderr })
}

fn packages(query: &str, pacman: &mut impl PacmanService) -> Result<Vec<String>, Never> {
  let Ok(mut command) = Program::Pacman.command();
  let said = match pacman.query_output(command.arg(query)) {
    Ok(done) => match String::from_utf8(done.stdout) {
      Ok(said) => said,
      Err(fault) => {
        console_core_logging::warn!("pacman returned invalid UTF-8: {fault}");

        return Ok(Vec::new());
      }
    },
    Err(_would_not_start) => return Ok(Vec::new()),
  };

  Ok(said.split_whitespace().map(str::to_owned).collect())
}

#[must_use = "this effect does nothing until it is run"]
pub fn install<'a, Packages: PacmanService>(
  packages: impl IntoIterator<Item = &'a str>,
  mut heard: impl FnMut(&str, PacmanOutput),
) -> impl Effect<ExitStatus, io::Error, Packages> {
  move |pacman: &mut Packages| {
    install_with(packages, &mut heard, |listener, line, event| {
      listener(line, event);
      Ok(())
    })
    .run(pacman)
  }
}

pub fn install_with<'a, State, Packages: PacmanService>(
  packages: impl IntoIterator<Item = &'a str>,
  state: &mut State,
  heard: impl Fn(&mut State, &str, PacmanOutput) -> Result<(), Never>,
) -> impl Effect<ExitStatus, io::Error, Packages> {
  move |pacman: &mut Packages| install_packages(packages, state, heard, pacman)
}

#[must_use = "this effect does nothing until it is run"]
pub fn mark_explicit<'a, Packages: PacmanService>(
  packages: impl IntoIterator<Item = &'a str>,
) -> impl Effect<ExitStatus, io::Error, Packages> {
  move |pacman: &mut Packages| {
    let Ok(mut command) = Program::Pacman.command();

    pacman.status(
      command
        .args(["-D", "--asexplicit", "--quiet"])
        .args(packages),
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
  Removed,
  Absent,
}

#[must_use = "this effect does nothing until it is run"]
pub fn remove<Packages: PacmanService>(
  package: &str,
) -> impl Effect<Removal, io::Error, Packages> {
  move |pacman: &mut Packages| remove_package(package, pacman)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
  Owned,
  Unowned,
  Unknown,
}

#[derive(Debug, Clone, Copy)]
enum Query {
  Succeeded,
  Failed,
}

struct QueryOutput<'a> {
  status: Query,
  stdout: &'a str,
  stderr: &'a str,
}

#[must_use = "this effect does nothing until it is run"]
pub fn owner<Packages: PacmanService>(path: &Path) -> impl Effect<Ownership, Never, Packages> {
  move |pacman: &mut Packages| ownership(path, pacman)
}

fn read_owner(output: QueryOutput<'_>) -> Result<Ownership, Never> {
  let named = !output.stdout.trim().is_empty();
  let disowned = output.stderr.contains("No package owns");

  Ok(match (output.status, named, disowned) {
    (Query::Succeeded, true, false) => Ownership::Owned,
    (Query::Failed, false, true) => Ownership::Unowned,
    (Query::Succeeded, false, _)
    | (Query::Succeeded, true, true)
    | (Query::Failed, _, false)
    | (Query::Failed, true, true) => Ownership::Unknown,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_pacman_saying_so_plainly_is_an_answer_about_an_owner() {
    assert_eq!(
      read_owner(QueryOutput {
        status: Query::Succeeded,
        stdout: "inputplumber",
        stderr: "",
      }),
      Ok(Ownership::Owned)
    );
    assert_eq!(
      read_owner(QueryOutput {
        status: Query::Failed,
        stdout: "",
        stderr: "error: No package owns /etc/old.conf",
      }),
      Ok(Ownership::Unowned)
    );
    assert_eq!(
      read_owner(QueryOutput {
        status: Query::Failed,
        stdout: "",
        stderr: "pacman: No such file or directory",
      }),
      Ok(Ownership::Unknown)
    );
    assert_eq!(
      read_owner(QueryOutput {
        status: Query::Failed,
        stdout: "",
        stderr: "error: failed to read file '/etc': Permission denied",
      }),
      Ok(Ownership::Unknown)
    );
    assert_eq!(
      read_owner(QueryOutput {
        status: Query::Succeeded,
        stdout: "",
        stderr: "",
      }),
      Ok(Ownership::Unknown),
    );
  }
}
