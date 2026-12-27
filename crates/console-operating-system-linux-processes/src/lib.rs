//! Linux process observations from procfs, with filesystem operations
//! supplied by the file adapter.
//!
//! A process number is only a lookup key. Hold the returned descriptor when
//! observing a particular process across asynchronous work or PID reuse.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod sandbox;

use std::io;
use std::path::PathBuf;

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_never::Never;

use console_core_effect::portable::Effect;

#[derive(Clone, Copy)]
pub struct ProcessId(i64);

impl From<i64> for ProcessId {
  fn from(pid: i64) -> Self {
    Self(pid)
  }
}

impl From<i32> for ProcessId {
  fn from(pid: i32) -> Self {
    Self(i64::from(pid))
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CommandLine {
  Empty,
  Arguments(Vec<String>),
}

pub struct ProcessGroups {
  pub group: i32,
  pub terminal_foreground_group: i32,
}

impl ProcessId {
  #[must_use = "this effect does nothing until it is run"]
  pub fn command_line<Dependency: FileSystem>(
    self,
  ) -> impl Effect<CommandLine, io::Error, Dependency> {
    move |files: &mut Dependency| {
      let raw = filesystem::read_text(format!("/proc/{}/cmdline", self.0)).run(files)?;
      let Ok(decoded) = command_line(&raw);

      Ok(decoded)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn working_directory<Dependency: FileSystem>(
    self,
  ) -> impl Effect<PathBuf, io::Error, Dependency> {
    filesystem::read_link(format!("/proc/{}/cwd", self.0))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn executable<Dependency: FileSystem>(self) -> impl Effect<PathBuf, io::Error, Dependency> {
    filesystem::read_link(format!("/proc/{}/exe", self.0))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn groups<Dependency: FileSystem>(
    self,
  ) -> impl Effect<Option<ProcessGroups>, io::Error, Dependency> {
    move |files: &mut Dependency| {
      let raw = filesystem::read_text(format!("/proc/{}/stat", self.0)).run(files)?;
      let Ok(groups) = process_groups(&raw);

      Ok(groups)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn children<Dependency: FileSystem>(self) -> impl Effect<Vec<i32>, io::Error, Dependency> {
    move |files: &mut Dependency| {
      let tasks = filesystem::read_directory(format!("/proc/{}/task", self.0)).run(files)?;
      let mut children = Vec::new();

      for task in tasks.flatten() {
        match filesystem::read_text(task.path().join("children")).run(files) {
          Ok(listed) => {
            children.extend(listed.split_whitespace().flat_map(
              |word| match word.parse::<i32>() {
                Ok(pid) => Some(pid),
                Err(_invalid_pid) => None,
              },
            ))
          }
          Err(_unavailable_thread) => continue,
        }
      }

      Ok(children)
    }
  }
}

fn command_line(raw: &str) -> Result<CommandLine, Never> {
  let words = match raw.strip_suffix('\0') {
    Some(terminated) => terminated,
    None => raw,
  };

  Ok(match words {
    "" => CommandLine::Empty,
    listed => CommandLine::Arguments(listed.split('\0').map(str::to_owned).collect()),
  })
}

fn process_groups(raw: &str) -> Result<Option<ProcessGroups>, Never> {
  let mut fields = match raw.rsplit_once(')') {
    Some((_process_name, fields)) => fields.split_whitespace(),
    None => return Ok(None),
  };
  let group = fields.nth(2).and_then(|word| match word.parse() {
    Ok(pid) => Some(pid),
    Err(_invalid_pid) => None,
  });
  let foreground = fields.nth(2).and_then(|word| match word.parse() {
    Ok(pid) => Some(pid),
    Err(_invalid_pid) => None,
  });

  Ok(match (group, foreground) {
    (Some(process_group), Some(terminal_foreground_group)) => Some(ProcessGroups {
      group: process_group,
      terminal_foreground_group,
    }),
    (Some(_) | None, None) | (None, Some(_)) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn procfs_preserves_empty_arguments_before_the_final_terminator() {
    assert_eq!(
      command_line("editor\0\0file name\0\0"),
      Ok(CommandLine::Arguments(vec![
        "editor".to_owned(),
        "".to_owned(),
        "file name".to_owned(),
        "".to_owned()
      ])),
    );
    assert_eq!(command_line(""), Ok(CommandLine::Empty));
  }
}

pub fn observe_exit(process: std::num::NonZeroI32) -> io::Result<std::os::fd::OwnedFd> {
  use rustix::process::{Pid, PidfdFlags, pidfd_open};
  let pid = Pid::from_raw(process.get()).ok_or(io::ErrorKind::InvalidInput)?;
  pidfd_open(pid, PidfdFlags::empty()).map_err(io::Error::from)
}

pub fn current_number() -> Result<std::num::NonZeroI32, Never> {
  Ok(rustix::process::getpid().as_raw_nonzero())
}

pub fn parent_number() -> Result<Option<i32>, Never> {
  Ok(rustix::process::getppid().map(|process| process.as_raw_pid()))
}

pub fn require_live(process: std::num::NonZeroI32) -> io::Result<()> {
  let pid = rustix::process::Pid::from_raw(process.get()).ok_or(io::ErrorKind::InvalidInput)?;
  let checked_value = rustix::process::test_kill_process(pid)?;
  Ok(checked_value)
}

pub fn when_present<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  match result {
    Ok(value) => Ok(Some(value)),
    Err(fault) => match rustix::io::Errno::from_io_error(&fault) {
      Some(rustix::io::Errno::SRCH) => Ok(None),
      Some(_) | None => Err(fault),
    },
  }
}

pub fn host_name() -> Result<Vec<u8>, Never> {
  Ok(rustix::system::uname().nodename().to_bytes().to_vec())
}
