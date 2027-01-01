//! Resolve and launch registered external programs.
#![forbid(unsafe_code)]
pub use console_program_executables::external::{EVERY, Origin, Program};

use console_core_iteration::reject::*;

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use std::{
  path::{Path, PathBuf},
  process::Command,
};

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

struct RegisteredName<'a>(&'a std::ffi::OsStr);

impl AsRef<Path> for RegisteredName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

pub mod shell {
  pub use console_core_shells::*;
}

mod lookup;
pub use lookup::{Installed, installed, provide, provide_with};

pub struct LocalPrograms;

impl LocalPrograms {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

pub trait Programs {
  fn path_setting(&mut self) -> Result<Option<std::ffi::OsString>, Never>;

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata>;

  fn absolute(&mut self, at: &Path) -> std::io::Result<std::path::PathBuf>;

  fn capture(&mut self, command: &mut Command) -> std::io::Result<std::process::Output>;
}

impl Programs for LocalPrograms {
  fn path_setting(&mut self) -> Result<Option<std::ffi::OsString>, Never> {
    Ok(std::env::var_os("PATH"))
  }

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata> {
    console_operating_system_files_local::path_metadata(at)
  }

  fn absolute(&mut self, at: &Path) -> std::io::Result<std::path::PathBuf> {
    std::path::absolute(at)
  }

  fn capture(&mut self, command: &mut Command) -> std::io::Result<std::process::Output> {
    console_operating_system_processes::Effect::run(
      console_operating_system_processes::capture_output(),
      command,
    )
  }
}

pub use console_operating_system_processes::{PrivateLine, replace_process};

#[doc = "Construct a command from a caller-selected executable, such as a toolchain path or a configured program override."]
pub fn command_for(selected: impl AsRef<std::ffi::OsStr>) -> Result<Command, Never> {
  Ok(Command::new(selected))
}

pub trait ExternalCommand {
  #[must_use = "this effect does nothing until it is run"]
  fn provide<P: Programs>(self) -> impl Effect<Command, std::io::Error, P>;
  fn command(self) -> Result<Command, Never>;
  fn command_from(self, directory: &Path) -> Result<Command, Never>;
}

impl ExternalCommand for Program {
  #[doc = "Resolve a local executable before constructing its fallible launch command."]
  fn provide<ProgramService: Programs>(
    self,
  ) -> impl Effect<Command, std::io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let Ok(name) = self.name();
      let executable = provide(name).run(programs)?;

      Ok(Command::new(executable))
    }
  }

  fn command(self) -> Result<Command, Never> {
    let Ok(name) = self.name();

    Ok(Command::new(name))
  }

  fn command_from(self, directory: &Path) -> Result<Command, Never> {
    let Ok(name) = self.name();
    let path = Path::new(name);
    let mut parts = path.components();

    Ok(match (parts.next(), parts.next()) {
      (Some(std::path::Component::Normal(component)), None) => {
        Command::new(directory.join(RegisteredName(component)))
      }
      _ => Command::new(path),
    })
  }
}
#[derive(Debug)]
pub enum Unprinted {
  Absent,
  Unran(String, std::io::Error),
  NotText(String, std::string::FromUtf8Error),
}

impl std::fmt::Display for Unprinted {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unprinted::Absent => write!(to, "there was no program to run"),
      Unprinted::Unran(program, fault) => write!(to, "{program} would not run: {fault}"),
      Unprinted::NotText(program, fault) => {
        write!(to, "{program} printed invalid UTF-8: {fault}")
      }
    }
  }
}

impl std::error::Error for Unprinted {}

pub fn checked_bytes(response: std::process::Output) -> std::io::Result<Vec<u8>> {
  match response.status.code() {
    Some(0) => {
      return Ok(response.stdout);
    }
    Some(_) | None => {}
  }

  let stderr = std::str::from_utf8(&response.stderr).map_err(|fault| {
    std::io::Error::new(
      std::io::ErrorKind::InvalidData,
      format!(
        "The command exited with {} and printed unreadable diagnostics: {fault}",
        response.status
      ),
    )
  })?;
  let mut lines: Vec<_> = stderr.trim().lines().rev().take(10).collect();

  match lines.as_slice() {
    [] => Err(std::io::Error::other(format!(
      "The command exited with {}.",
      response.status
    ))),
    _diagnostic => {
      lines.reverse();
      Err(std::io::Error::other(lines.join("\n")))
    }
  }
}

pub fn checked_text(program: &str, output: std::process::Output) -> std::io::Result<String> {
  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout).map_err(std::io::Error::other),
    Some(_) | None => {
      let detail = match std::str::from_utf8(&output.stderr) {
        Ok(message) => message.trim().to_owned(),
        Err(fault) => format!("Invalid UTF-8 in stderr: {fault}"),
      };

      Err(std::io::Error::other(format!(
        "{program} exited with {}. {detail}",
        output.status
      )))
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_output<Word: AsRef<str>, ProgramService: Programs>(
  arguments: &[Word],
) -> impl Effect<String, Unprinted, ProgramService> {
  move |programs: &mut ProgramService| capture(arguments, programs)
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_text<Dependency: Programs>(
  mut command: Command,
) -> impl Effect<String, std::io::Error, Dependency> {
  move |programs: &mut Dependency| {
    let output = programs.capture(&mut command)?;

    match (output.status.code(), output) {
      (Some(0), done) => String::from_utf8(done.stdout).map_err(std::io::Error::other),
      (Some(_) | None, failed) => {
        let detail = std::str::from_utf8(&failed.stderr).map_err(std::io::Error::other)?;
        Err(std::io::Error::other(format!(
          "{} {}",
          failed.status,
          detail.trim()
        )))
      }
    }
  }
}

fn capture<Word: AsRef<str>, P: Programs>(
  arguments: &[Word],
  programs: &mut P,
) -> Result<String, Unprinted> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Err(Unprinted::Absent),
  };
  let name = program.as_ref();
  let executable = executable(name, programs)?;
  let mut command = Command::new(executable);
  command.args(rest.iter().map(AsRef::as_ref));

  read_output(name, &mut command, programs)
}

fn executable<P: Programs>(name: &str, programs: &mut P) -> Result<PathBuf, Unprinted> {
  let Ok(resolution) = console_operating_system_processes::launch_resolution();

  match resolution {
    console_operating_system_processes::LaunchResolution::Search => provide(name)
      .run(programs)
      .map_err(|fault| Unprinted::Unran(name.to_string(), fault)),
    console_operating_system_processes::LaunchResolution::System => Ok(PathBuf::from(name)),
  }
}

fn read_output<P: Programs>(
  name: &str,
  command: &mut Command,
  programs: &mut P,
) -> Result<String, Unprinted> {
  match programs.capture(command) {
    Ok(done) => {
      String::from_utf8(done.stdout).map_err(|fault| Unprinted::NotText(name.to_string(), fault))
    }
    Err(fault) => Err(Unprinted::Unran(name.to_string(), fault)),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn path<ProgramService: Programs>() -> impl Effect<Option<String>, Never, ProgramService> {
  |programs: &mut ProgramService| {
    let Ok(configured) = programs.path_setting();
    let text = configured.as_deref().and_then(std::ffi::OsStr::to_str);

    Ok(text.reject(|value| value.is_empty()).map(str::to_owned))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn path_entries<ProgramService: Programs>()
-> impl Effect<Option<Vec<std::path::PathBuf>>, Never, ProgramService> {
  |programs: &mut ProgramService| {
    let Ok(configured) = programs.path_setting();

    Ok(configured.map(|path| std::env::split_paths(&path).collect()))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn no_two_programs_answer_to_the_same_name() {
    let mut names: Vec<&str> = EVERY
      .iter()
      .map(|program| {
        let Ok(name) = program.name();
        name
      })
      .collect();
    names.sort_unstable();
    let mut once = names.clone();
    once.dedup();

    assert_eq!(once, names, "two variants share a name");
  }

  #[test]
  fn registered_programs_use_the_directory_for_bare_names_and_keep_absolute_paths() {
    let directory = Path::new("/registered-programs");

    for program in EVERY {
      let Ok(name) = program.name();
      let path = Path::new(name);
      let Ok(command) = program.command_from(directory);
      let placed = Path::new(command.get_program());

      match path.components().next() {
        Some(std::path::Component::RootDir | std::path::Component::Prefix(_)) => {
          assert_eq!(placed, path)
        }
        Some(
          std::path::Component::Normal(_)
          | std::path::Component::CurDir
          | std::path::Component::ParentDir,
        )
        | None => {
          assert_eq!(path.file_name(), Some(std::ffi::OsStr::new(name)));
          assert_eq!(placed.parent(), Some(directory));
          assert_eq!(placed.file_name(), path.file_name());
        }
      }
    }
  }

  #[test]
  fn the_argv_starts_with_the_program() {
    let Ok(arguments) = Program::Hyprctl.arguments(&["monitors", "-j"]);

    assert_eq!(arguments, ["hyprctl", "monitors", "-j"]);
  }

  #[test]
  fn owned_words_are_carried_the_same_way() {
    let told = vec!["trash".to_string(), "--".to_string()];

    let Ok(words) = Program::Gio.words(told);

    assert_eq!(words, ["gio", "trash", "--"]);
  }
}
