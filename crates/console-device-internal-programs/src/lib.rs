//! Resolve installed Console executables and siblings of the running program.
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;
pub use console_program_executables::internal::*;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub trait InternalCommand {
  #[must_use = "this effect does nothing until it is run"]
  fn at<P: InternalPrograms>(self) -> impl Effect<PathBuf, Never, P>;
  #[must_use = "this effect does nothing until it is run"]
  fn command<P: InternalPrograms>(self) -> impl Effect<Command, Never, P>;
}
impl InternalCommand for InternalProgram {
  fn at<Dependency: InternalPrograms>(self) -> impl Effect<PathBuf, Never, Dependency> {
    let Ok(named) = self.name();

    beside_this_program(named)
  }

  fn command<Dependency: InternalPrograms>(self) -> impl Effect<Command, Never, Dependency> {
    move |programs: &mut Dependency| {
      let Ok(at) = self.at().run(programs);
      Ok(Command::new(at))
    }
  }
}

pub trait InternalPrograms {
  fn current_executable(&mut self) -> std::io::Result<PathBuf>;

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata>;
}

pub struct LocalInternalPrograms;

impl LocalInternalPrograms {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide(Self).run(&mut ())
  }
}

impl InternalPrograms for LocalInternalPrograms {
  fn current_executable(&mut self) -> std::io::Result<PathBuf> {
    std::env::current_exe()
  }

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata> {
    console_operating_system_files_local::path_metadata(at)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn current_command<Dependency: InternalPrograms>()
-> impl Effect<Command, std::io::Error, Dependency> {
  |programs: &mut Dependency| {
    let executable = programs.current_executable()?;

    Ok(Command::new(executable))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn beside_this_program<Dependency: InternalPrograms>(
  named: &str,
) -> impl Effect<PathBuf, Never, Dependency> {
  move |programs: &mut Dependency| locate(named, programs)
}

fn locate(named: &str, programs: &mut impl InternalPrograms) -> Result<PathBuf, Never> {
  let named_path = Path::new(named);

  match Sibling::of(named_path) {
    Ok(Some(sibling)) => beside_running(sibling, named, programs),
    Ok(None) => Ok(named_path.to_path_buf()),
  }
}

fn beside_running(
  sibling: Sibling<'_>,
  named: &str,
  programs: &mut impl InternalPrograms,
) -> Result<PathBuf, Never> {
  let running = match programs.current_executable() {
    Ok(running) => running,
    Err(_this_program_cannot_say_where_it_is) => return Ok(PathBuf::from(named)),
  };
  let beside = running.parent();
  let above_that = beside.and_then(Path::parent);
  let candidates = [beside, above_that]
    .into_iter()
    .flatten()
    .map(|at| at.join(sibling));

  match found(candidates, programs) {
    Ok(Some(at)) => Ok(at),
    Ok(None) => Ok(PathBuf::from(named)),
  }
}

fn found(
  candidates: impl IntoIterator<Item = PathBuf>,
  programs: &mut impl InternalPrograms,
) -> Result<Option<PathBuf>, Never> {
  for at in candidates {
    match programs.metadata(&at) {
      Ok(entry) => match RegularFile::from(entry.is_file()) {
        RegularFile::Regular => return Ok(Some(at)),
        RegularFile::Other => {}
      },
      Err(_candidate_metadata_unavailable) => continue,
    }
  }

  Ok(None)
}

#[derive(Clone, Copy)]
struct Sibling<'a>(&'a Path);

impl<'a> Sibling<'a> {
  fn of(path: &'a Path) -> Result<Option<Self>, Never> {
    let stays_beside = path.file_name().is_some_and(|_| {
      path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    });

    Ok(stays_beside.then_some(Self(path)))
  }
}

impl AsRef<Path> for Sibling<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
