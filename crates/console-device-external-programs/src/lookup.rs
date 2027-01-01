//! Resolve executable paths without starting a process.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;

use super::{Effect, Programs, path_entries};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
  Yes,
  No,
}

impl From<bool> for Installed {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

struct ProgramName<'a>(&'a OsStr);

struct InvalidProgramName;

impl<'a> ProgramName<'a> {
  fn new(program: &'a OsStr) -> Result<Self, InvalidProgramName> {
    match program.as_encoded_bytes() {
      b"" | b"." | b".." => Err(InvalidProgramName),
      bytes => match bytes.iter().find(|&&byte| match byte {
        0 => true,
        _ => std::path::is_separator(char::from(byte)),
      }) {
        Some(_separator) => Err(InvalidProgramName),
        None => Ok(Self(program)),
      },
    }
  }
}

impl AsRef<Path> for ProgramName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed<ProgramService: Programs>(
  program: impl AsRef<OsStr>,
) -> impl Effect<Installed, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    Ok(match provide(program).run(programs) {
      Ok(_executable) => Installed::Yes,
      Err(_not_runnable) => Installed::No,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn provide<ProgramService: Programs>(
  program: impl AsRef<OsStr>,
) -> impl Effect<PathBuf, io::Error, ProgramService> {
  provide_with(program, |_| Ok(()))
}

#[doc = "Check platform access per candidate and return the absolute path with symlinks intact."]
#[must_use = "this effect does nothing until it is run"]
pub fn provide_with<ProgramService: Programs>(
  program: impl AsRef<OsStr>,
  access: impl Fn(&Path) -> io::Result<()>,
) -> impl Effect<PathBuf, io::Error, ProgramService> {
  move |programs: &mut ProgramService| resolve(program.as_ref(), access, programs)
}

fn resolve<P: Programs>(
  requested: &OsStr,
  access: impl Fn(&Path) -> io::Result<()>,
  programs: &mut P,
) -> io::Result<PathBuf> {
  let lookup = match ProgramName::new(requested) {
    Ok(name) => search(&name, access, programs),
    Err(InvalidProgramName) => check(Path::new(requested), access, programs),
  };

  lookup.map_err(|error| {
    io::Error::new(
      error.kind(),
      format!(
        "executable {} is unavailable: {error}",
        Path::new(requested).display()
      ),
    )
  })
}

fn search<P: Programs>(
  name: &ProgramName<'_>,
  access: impl Fn(&Path) -> io::Result<()>,
  programs: &mut P,
) -> io::Result<PathBuf> {
  let Ok(entries) = path_entries().run(programs);
  let directories = match entries {
    Some(configured) => configured,
    None => {
      let Ok(defaults) = console_operating_system_processes::default_search_path();
      defaults
    }
  };

  located(directories, name, access, programs)
}

fn located<P: Programs>(
  directories: impl IntoIterator<Item = PathBuf>,
  name: &ProgramName<'_>,
  access: impl Fn(&Path) -> io::Result<()>,
  programs: &mut P,
) -> io::Result<PathBuf> {
  let mut fault = io::Error::new(
    io::ErrorKind::NotFound,
    "not found in the executable search path",
  );

  for directory in directories {
    match found_in(&directory, name, &access, programs, &mut fault) {
      Ok(Some(executable)) => return Ok(executable),
      Ok(None) => {}
    }
  }

  Err(fault)
}

fn found_in<P: Programs>(
  directory: &Path,
  name: &ProgramName<'_>,
  access: &impl Fn(&Path) -> io::Result<()>,
  programs: &mut P,
  fault: &mut io::Error,
) -> ::core::result::Result<Option<PathBuf>, ::console_core_never::Never> {
  Ok(match check(&directory.join(name), access, programs) {
    Ok(executable) => Some(executable),
    Err(error) => match error.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => None,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        *fault = error;
        None
      }
    },
  })
}

fn check<P: Programs>(
  at: &Path,
  access: impl FnOnce(&Path) -> io::Result<()>,
  programs: &mut P,
) -> io::Result<PathBuf> {
  let about = programs.metadata(at)?;
  console_operating_system_processes::require_executable(&about)?;
  access(at)?;
  programs.absolute(at)
}
