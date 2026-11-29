//! Per-user installation and launcher entry points. Root is unnecessary.

mod installation;

use std::env;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;

use console_core_external_programs::Program;
use rustix::fs::{Mode, OFlags};

use crate::{Command, Paths, Result, dashboard, private_directory};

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

fn start_recorder(paths: &Paths) -> Result<()> {
  let Ok(mut systemctl) = Program::Systemctl.command();
  let managed = systemctl
    .args(["--user", "start", "habits.service"])
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status();

  match bool::then_some(managed.is_ok_and(|status| status.success()), ()) {
    Some(()) => {
      let Ok(mut systemctl_2) = Program::Systemctl.command();
      let active = systemctl_2
        .args(["--user", "is-active", "--quiet", "habits.service"])
        .status();

      match bool::then_some(active.is_ok_and(|status| status.success()), ()) {
        Some(()) => {
          return Ok(());
        }
        None => {}
      }
    }
    None => {}
  }

  private_directory(&paths.runtime)?;
  let log = rustix::fs::open(
    paths.runtime.join("recorder.log"),
    OFlags::CREATE | OFlags::WRONLY | OFlags::APPEND | OFlags::CLOEXEC,
    Mode::RUSR | Mode::WUSR,
  )?;
  let log_2 = fs::File::from(log);
  Command::new({
    let checked_value = env::current_exe()?;
    checked_value
  })
  .arg("record")
  .process_group(0)
  .stdin(Stdio::null())
  .stdout(Stdio::null())
  .stderr(log_2)
  .spawn()?;
  Ok(())
}

pub fn open(paths: &Paths) -> Result<()> {
  start_recorder(paths)?;
  dashboard::open(paths)
}
