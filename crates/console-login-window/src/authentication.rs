use std::io;
use std::path::PathBuf;

use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_operating_system_linux::Effect;
use rustix::fs::{FileType, Mode, OFlags, ResolveFlags, fstat, open, openat, openat2};
use rustix::io::Errno;

use crate::system::LoginResources;

pub const PAM_DIRECTORY: &str = "/etc/console-auth";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
  Available,
  Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
  Pending,
  Accepted,
  Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PamService {
  Fingerprint,
  Password,
  LongPassword,
}

pub(crate) trait AuthenticationFiles {
  fn configured_type(&mut self, name: &str) -> rustix::io::Result<FileType>;
}

pub(crate) struct LocalAuthenticationFiles;

impl LocalAuthenticationFiles {
  pub(crate) fn run<Value, Error>(
    effect: impl Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    effect.run(&mut Self)
  }
}

impl PamService {
  pub(crate) fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Fingerprint => "console-fingerprint",
      Self::Password => "console-lock-password",
      Self::LongPassword => "console-lock-password-long",
    })
  }

  #[must_use]
  pub(crate) fn availability<Dependency: AuthenticationFiles>(
    self,
  ) -> impl Effect<Availability, Never, Dependency> {
    move |files: &mut Dependency| {
      let Ok(name) = self.name();
      Ok(match files.configured_type(name) {
        Ok(FileType::RegularFile) => Availability::Available,
        Ok(_) | Err(Errno::NOENT) => Availability::Unavailable,
        Err(fault) => {
          console_core_logging::warn!("cannot open PAM service {name}: {fault}");
          Availability::Unavailable
        }
      })
    }
  }
}

impl AuthenticationFiles for LocalAuthenticationFiles {
  fn configured_type(&mut self, name: &str) -> rustix::io::Result<FileType> {
    let rules = open(
      PAM_DIRECTORY,
      OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
      Mode::empty(),
    )?;
    let flags = OFlags::PATH | OFlags::CLOEXEC;
    let opened = openat2(
      &rules,
      name,
      flags,
      Mode::empty(),
      ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
    );
    let config = match opened {
      Ok(file) => Ok(file),
      Err(Errno::NOSYS) => openat(&rules, name, flags | OFlags::NOFOLLOW, Mode::empty()),
      Err(fault) => Err(fault),
    };
    let file = config?;
    let metadata = fstat(&file)?;
    Ok(FileType::from_raw_mode(metadata.st_mode))
  }
}

#[must_use]
pub fn worker_path<Dependency: LoginResources>() -> impl Effect<PathBuf, io::Error, Dependency> {
  const WORKER: &str = {
    let Ok(name) = InternalProgram::LoginWindow.name();
    name
  };
  |system: &mut Dependency| {
    let here = system.executable()?;
    let folder = here.parent().ok_or(io::ErrorKind::NotFound)?;
    Ok(folder.join(WORKER))
  }
}
