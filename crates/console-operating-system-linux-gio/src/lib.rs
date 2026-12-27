//! Linux desktop services backed by the GIO command-line tool.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Command;

use console_applications::service::{Availability, Effect, Launcher, Trash};
use console_core_external_programs::{Installed, LocalPrograms, Program, Programs, installed};
use console_core_never::Never;
use console_program_contract::Executable;

const TRASH: [&str; 2] = ["trash", "--"];

pub struct Gio<Dependency = LocalPrograms>(pub Dependency);

impl Gio {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self(LocalPrograms))
  }
}

impl<Dependency: Programs> Launcher for Gio<Dependency> {
  type Application = Path;
  type Options = OsStr;
  type Error = io::Error;

  fn available(&mut self) -> Result<Availability, Never> {
    let Ok(name) = Program::Gio.name();
    let Ok(found) = installed(name).run(&mut self.0);
    Ok(match found {
      Installed::Yes => Availability::Available,
      Installed::No => Availability::Unavailable,
    })
  }

  fn launch(&mut self, entry: &Path, search_path: Option<&OsStr>) -> io::Result<()> {
    let Ok(mut command) = launch_command(entry);

    match search_path {
      Some(path) => {
        command.env("PATH", path);
      }
      None => {}
    }

    let output = self.0.capture(&mut command)?;
    console_core_external_programs::checked_bytes(output).map(|_| ())
  }
}

pub fn launch_command(entry: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::Gio.command();

  command.arg("launch").arg(entry);

  Ok(command)
}

pub fn trash_command(paths: &[String]) -> Result<console_program_contract::Command, Never> {
  let arguments = TRASH
    .into_iter()
    .map(str::to_owned)
    .chain(paths.iter().cloned())
    .collect();

  Ok(console_program_contract::Command {
    program: Executable::External(Program::Gio),
    arguments,
  })
}

impl<Dependency: Programs> Trash for Gio<Dependency> {
  type Target = Path;
  type Error = io::Error;

  fn trash(&mut self, path: &Path) -> io::Result<()> {
    let mut command = Program::Gio.provide().run(&mut self.0)?;
    let output = self.0.capture(command.args(TRASH).arg(path))?;

    match output.status.code() {
      Some(0) => Ok(()),
      Some(_) | None => {
        #[cfg_attr(
          dylint_lib = "explicit089_no_lossy_text",
          expect(
            explicit089_no_lossy_text,
            reason = "GIO's stderr is displayed as diagnostic text and drives no decision"
          )
        )]
        let stderr = String::from_utf8_lossy(&output.stderr);

        Err(io::Error::other(format!(
          "moving {} to the trash failed ({}): {}",
          path.display(),
          output.status,
          stderr.trim(),
        )))
      }
    }
  }
}
