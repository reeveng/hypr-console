//! Project-scoped commands for the mise tool manager.

#![forbid(unsafe_code)]

pub mod applications;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Effect, LocalPrograms, Program, Programs};

pub enum Operation<'a> {
  Status,
  Install,
  PreviewUpdate,
  UpdateLock,
  Run(&'a [OsString]),
}

pub trait ToolService {
  type Programs: Programs;

  fn programs(&mut self) -> &mut Self::Programs;

  fn home(&mut self) -> io::Result<PathBuf>;

  fn check_configuration(&mut self, at: &Path) -> io::Result<()>;
}

pub struct LocalTools(LocalPrograms);

impl Default for LocalTools {
  fn default() -> Self {
    Self(LocalPrograms)
  }
}

impl LocalTools {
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

impl ToolService for LocalTools {
  type Programs = LocalPrograms;

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.0
  }

  fn home(&mut self) -> io::Result<PathBuf> {
    let Ok(home) = console_device_locations::LocalPlaces::run(console_device_locations::home());

    home.ok_or_else(|| io::Error::other("Home directory is unavailable"))
  }

  fn check_configuration(&mut self, at: &Path) -> io::Result<()> {
    console_operating_system_files_local::path_metadata(at).map(drop)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn command<Tools: ToolService>(
  project: &Path,
  operation: Operation<'_>,
) -> impl Effect<Command, io::Error, Tools> {
  move |tools: &mut Tools| {
    let parent = project.parent().ok_or(io::ErrorKind::InvalidInput)?;
    tools.check_configuration(&project.join("mise.toml"))?;
    let mut mise = Program::Mise.provide().run(tools.programs())?;

    mise
      .current_dir(project)
      .env("MISE_CEILING_PATHS", parent)
      .env("MISE_GLOBAL_CONFIG_FILE", "/dev/null/console-mise.toml")
      .env("MISE_SYSTEM_CONFIG_FILE", "/dev/null/console-mise.toml")
      .env("MISE_SYSTEM_DEPS", "warn")
      .env("MISE_LOCKED_REQUIRE_CHECKSUM", "1")
      .env("MISE_AUTO_INSTALL", "0")
      .env("MISE_SELF_UPDATE_AUTO", "0")
      .env("MISE_YES", "0");

    match operation {
      Operation::Status => mise.args(["ls", "--project"]),
      Operation::Install => mise.args(["install", "--locked"]),
      Operation::PreviewUpdate => mise.args(["lock", "--bump", "--dry-run"]),
      Operation::UpdateLock => mise.args(["lock", "--bump"]),
      Operation::Run(arguments) => mise.args(["exec", "--locked", "--"]).args(arguments),
    };

    Ok(mise)
  }
}
