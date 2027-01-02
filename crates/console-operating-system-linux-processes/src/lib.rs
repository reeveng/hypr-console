//! Linux process observations from procfs, with filesystem operations
//! supplied by the file adapter.
//!
//! A process number is only a lookup key. Hold the returned descriptor when
//! observing a particular process across asynchronous work or PID reuse.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

pub mod exposure;
pub mod network_activity;
pub mod sandbox;
pub use console_operating_system_linux_process_execution::{observe_exit, pipe, require_live};

use std::io;
use std::path::PathBuf;

use console_core_never::Never;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};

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
          Ok(listed) => children.extend(listed.split_whitespace().flat_map(|word| {
            let Ok(pid) = process_number(word);
            pid
          })),
          Err(_unavailable_thread) => continue,
        }
      }

      Ok(children)
    }
  }
}

fn descriptor_target(
  entry: io::Result<filesystem::DirectoryEntry>,
  files: &mut impl FileSystem,
) -> io::Result<std::path::PathBuf> {
  let descriptor = entry?;
  filesystem::read_link(descriptor.path()).run(files)
}

fn socket_inode(target: &str) -> io::Result<Option<u64>> {
  let value = match target.strip_prefix("socket:[") {
    None => return Ok(None),
    Some(value) => value,
  };
  let digits = value.strip_suffix(']').ok_or(io::ErrorKind::InvalidData)?;
  let inode = digits.parse().map_err(|_| io::ErrorKind::InvalidData)?;

  Ok(Some(inode))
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

fn process_number(word: &str) -> Result<Option<i32>, Never> {
  Ok(match word.parse() {
    Ok(pid) => Some(pid),
    Err(_invalid_pid) => None,
  })
}

fn process_groups(raw: &str) -> Result<Option<ProcessGroups>, Never> {
  let mut fields = match raw.rsplit_once(')') {
    Some((_process_name, fields)) => fields.split_whitespace(),
    None => return Ok(None),
  };
  let number = |word| {
    let Ok(pid) = process_number(word);
    pid
  };
  let process_group = fields.nth(2).and_then(number);
  let foreground = fields.nth(2).and_then(number);

  Ok(
    process_group
      .zip(foreground)
      .map(|(group, terminal_foreground_group)| ProcessGroups {
        group,
        terminal_foreground_group,
      }),
  )
}

pub fn current_number() -> Result<std::num::NonZeroI32, Never> {
  Ok(rustix::process::getpid().as_raw_nonzero())
}

pub fn parent_number() -> Result<Option<i32>, Never> {
  Ok(rustix::process::getppid().map(|process| process.as_raw_pid()))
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
