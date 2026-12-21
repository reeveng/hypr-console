//! Per-user installation and launcher entry points. Root is unnecessary.

mod installation;

use std::env;
use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::{self, AppendFile};
use console_core_external_programs::{Effect, Program};
use console_program_lifetime::{let_go, wait_for_exit};

use crate::dashboard::DashboardServices;
use crate::{Command, Failure, Paths, PrivateDirectories, Result};
use crate::{dashboard, private_directory};

pub use installation::install;

pub fn shell_word(path: &Path) -> Result<String> {
  let text = path.to_str().ok_or("installation path must be UTF-8")?;
  Ok(format!("'{}'", text.replace('\'', "'\\''")))
}

fn quoted(path: &Path) -> Result<String> {
  let text = path.to_str().ok_or("installation path must be UTF-8")?;

  match Membership::from(text.contains(['\n', '\r'])) {
    Membership::Included => {
      return Err(Box::from("installation path contains a newline"));
    }
    Membership::Excluded => {}
  }

  Ok(format!(
    "\"{}\"",
    text
      .replace('\\', "\\\\")
      .replace('"', "\\\"")
      .replace('%', "%%")
  ))
}

pub trait RecorderLauncher: PrivateDirectories {
  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn log(&mut self, at: &Path) -> io::Result<File>;

  fn current_executable(&mut self) -> io::Result<PathBuf>;

  fn start(&mut self, command: &mut Command) -> io::Result<()>;
}

pub struct LocalLauncher;

impl PrivateDirectories for LocalLauncher {
  fn create_private(&mut self, at: &Path) -> io::Result<()> {
    LocalFiles::run(filesystem::create_private_folders(at))
  }
}

impl RecorderLauncher for LocalLauncher {
  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }

  fn log(&mut self, at: &Path) -> io::Result<File> {
    LocalFiles::run(filesystem::open_append(
      at,
      AppendFile::CreatePrivateIfMissing,
    ))
  }

  fn current_executable(&mut self) -> io::Result<PathBuf> {
    env::current_exe()
  }

  fn start(&mut self, command: &mut Command) -> io::Result<()> {
    let _started = let_go().run(command)?;
    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn executable<Dependency: RecorderLauncher>() -> impl Effect<PathBuf, io::Error, Dependency> {
  RecorderLauncher::current_executable
}

enum RecorderService {
  Running,
  UseStandalone,
}

fn managed_recorder(
  launcher: &mut impl RecorderLauncher,
) -> std::result::Result<RecorderService, console_core_never::Never> {
  let Ok(mut systemctl) = Program::Systemctl.command();
  systemctl
    .args(["--user", "start", "habits.service"])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  let started = match launcher.wait(&mut systemctl) {
    Ok(status) => status,
    Err(fault) => {
      console_core_logging::debug!(
        "could not start habits.service through the user manager: {fault}"
      );
      return Ok(RecorderService::UseStandalone);
    }
  };

  match started.code() {
    Some(0) => {}
    Some(_) | None => {
      console_core_logging::debug!("starting habits.service returned {started}");
      return Ok(RecorderService::UseStandalone);
    }
  }

  let Ok(mut probe) = Program::Systemctl.command();
  probe.args(["--user", "is-active", "--quiet", "habits.service"]);

  Ok(match launcher.wait(&mut probe) {
    Ok(status) => match status.code() {
      Some(0) => RecorderService::Running,
      Some(_) | None => {
        console_core_logging::debug!("habits.service is not active after startup ({status})");
        RecorderService::UseStandalone
      }
    },
    Err(fault) => {
      console_core_logging::debug!(
        "could not check habits.service through the user manager: {fault}"
      );
      RecorderService::UseStandalone
    }
  })
}

fn start_recorder(paths: &Paths, launcher: &mut impl RecorderLauncher) -> Result<()> {
  let Ok(service) = managed_recorder(launcher);

  match service {
    RecorderService::Running => return Ok(()),
    RecorderService::UseStandalone => {}
  }

  private_directory(&paths.runtime).run(launcher)?;
  let log = launcher.log(&paths.runtime.join("recorder.log"))?;
  let executable = executable().run(launcher)?;
  let Ok(mut recorder) = console_core_external_programs::command_for(executable);
  recorder
    .arg("record")
    .process_group(0)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(log);
  launcher.start(&mut recorder)?;
  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn open<Launcher: RecorderLauncher, Dashboard: DashboardServices>(
  paths: &Paths,
) -> impl Effect<(), Failure, (Launcher, Dashboard)> {
  move |(launcher, desktop): &mut (Launcher, Dashboard)| {
    start_recorder(paths, launcher)?;
    dashboard::open(paths).run(desktop)
  }
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
