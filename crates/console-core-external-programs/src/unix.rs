//! Resolve Unix executables without starting a process.

use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::PermissionsExt;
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
      bytes => match (bytes.contains(&0) || bytes.contains(&b'/')).then_some(()) {
        Some(()) => Err(InvalidProgramName),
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

#[cfg_attr(
  dylint_lib = "explicit001_fallible_result",
  expect(
    explicit001_fallible_result,
    reason = "availability callers need a yes or no; provide returns the lookup error when needed"
  )
)]
#[must_use]
pub fn installed<ProgramService: Programs>(
  program: impl AsRef<OsStr>,
) -> impl Effect<Installed, Never, ProgramService> {
  move |programs: &mut ProgramService| Ok(Installed::from(provide(program).run(programs).is_ok()))
}

#[must_use]
pub fn provide<ProgramService: Programs>(
  program: impl AsRef<OsStr>,
) -> impl Effect<PathBuf, io::Error, ProgramService> {
  provide_with(program, |_| Ok(()))
}

#[doc = "Check platform access per candidate and return the absolute path with symlinks intact."]
#[must_use]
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
    None => vec![PathBuf::from("/bin"), PathBuf::from("/usr/bin")],
  };
  let mut fault = io::Error::new(
    io::ErrorKind::NotFound,
    "not found in the executable search path",
  );

  for directory in directories {
    match check(&directory.join(name), &access, programs) {
      Ok(executable) => return Ok(executable),
      Err(error) => match (error.kind() == io::ErrorKind::NotFound).then_some(()) {
        Some(()) => continue,
        None => fault = error,
      },
    }
  }

  Err(fault)
}

const RUNNABLE: u32 = 0o111;

fn check<P: Programs>(
  at: &Path,
  access: impl FnOnce(&Path) -> io::Result<()>,
  programs: &mut P,
) -> io::Result<PathBuf> {
  let about = programs.metadata(at)?;

  match (about.is_file(), about.permissions().mode() & RUNNABLE) {
    (false, _) => Err(io::Error::new(
      io::ErrorKind::InvalidInput,
      "expected a regular file",
    )),
    (true, 0) => Err(io::Error::new(
      io::ErrorKind::PermissionDenied,
      "file is not executable",
    )),
    (true, _) => {
      access(at)?;
      programs.absolute(at)
    }
  }
}
