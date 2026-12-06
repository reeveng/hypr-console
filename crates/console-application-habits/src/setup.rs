//! Per-user installation and launcher entry points. Root is unnecessary.

mod installation;

use std::env;
use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use console_core_external_programs::{Effect, Program};
use console_program_lifetime::{let_go, wait_for_exit};
use rustix::fs::{Mode, OFlags};

use crate::dashboard::DashboardServices;
use crate::{Command, Failure, LocalPrivateDirectories, Paths, PrivateDirectories, Result};
use crate::{dashboard, private_directory};

pub use installation::install;

pub fn shell_word(path: &Path) -> Result<String> {
  let text = path.to_str().ok_or("installation path must be UTF-8")?;
  Ok(format!("'{}'", text.replace('\'', "'\\''")))
}

fn quoted(path: &Path) -> Result<String> {
  let text = path.to_str().ok_or("installation path must be UTF-8")?;

  match bool::then_some(text.contains(['\n', '\r']), ()) {
    Some(()) => {
      return Err(Box::from("installation path contains a newline"));
    }
    None => {}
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
    private_directory(at).run(&mut LocalPrivateDirectories)
  }
}

impl RecorderLauncher for LocalLauncher {
  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }

  fn log(&mut self, at: &Path) -> io::Result<File> {
    let log = rustix::fs::open(
      at,
      OFlags::CREATE | OFlags::WRONLY | OFlags::APPEND | OFlags::CLOEXEC,
      Mode::RUSR | Mode::WUSR,
    )?;
    Ok(File::from(log))
  }

  fn current_executable(&mut self) -> io::Result<PathBuf> {
    env::current_exe()
  }

  fn start(&mut self, command: &mut Command) -> io::Result<()> {
    let _started = let_go().run(command)?;
    Ok(())
  }
}

#[must_use]
pub fn executable<Dependency: RecorderLauncher>() -> impl Effect<PathBuf, io::Error, Dependency> {
  RecorderLauncher::current_executable
}

fn start_recorder(paths: &Paths, launcher: &mut impl RecorderLauncher) -> Result<()> {
  let Ok(mut systemctl) = Program::Systemctl.command();
  systemctl
    .args(["--user", "start", "habits.service"])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  let managed = launcher.wait(&mut systemctl);

  match bool::then_some(managed.is_ok_and(|status| status.success()), ()) {
    Some(()) => {
      let Ok(mut systemctl_2) = Program::Systemctl.command();
      systemctl_2.args(["--user", "is-active", "--quiet", "habits.service"]);
      let active = launcher.wait(&mut systemctl_2);

      match bool::then_some(active.is_ok_and(|status| status.success()), ()) {
        Some(()) => {
          return Ok(());
        }
        None => {}
      }
    }
    None => {}
  }

  private_directory(&paths.runtime).run(launcher)?;
  let log = launcher.log(&paths.runtime.join("recorder.log"))?;
  let executable = executable().run(launcher)?;
  let mut recorder = Command::new(executable);
  recorder
    .arg("record")
    .process_group(0)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(log);
  launcher.start(&mut recorder)?;
  Ok(())
}

#[must_use]
pub fn open<Launcher: RecorderLauncher, Dashboard: DashboardServices>(
  paths: &Paths,
) -> impl Effect<(), Failure, (Launcher, Dashboard)> {
  move |(launcher, desktop): &mut (Launcher, Dashboard)| {
    start_recorder(paths, launcher)?;
    dashboard::open(paths).run(desktop)
  }
}
