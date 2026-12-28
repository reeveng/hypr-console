use std::io;
use std::path::{Path, PathBuf};

use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_operating_system::Effect;
use console_operating_system::files::transactions;
use console_operating_system::files::transactions::EntryKind;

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
  Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PamService {
  Fingerprint,
  Password,
  LongPassword,
}

pub trait AuthenticationFiles {
  fn configured_type(&mut self, name: &str) -> io::Result<EntryKind>;
}

pub struct LocalAuthenticationFiles;

impl LocalAuthenticationFiles {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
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

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn availability<Dependency: AuthenticationFiles>(
    self,
  ) -> impl Effect<Availability, Never, Dependency> {
    move |files: &mut Dependency| {
      let Ok(name) = self.name();
      Ok(match files.configured_type(name) {
        Ok(EntryKind::Regular) => Availability::Available,
        Ok(EntryKind::Other) => Availability::Unavailable,
        Err(fault) => match console_core_computer_concepts::Equality::from(
          fault.kind() == io::ErrorKind::NotFound,
        ) {
          console_core_computer_concepts::Equality::Equal => Availability::Unavailable,
          console_core_computer_concepts::Equality::Unequal => {
            console_core_logging::warn!("cannot open PAM service {name}: {fault}");
            Availability::Unavailable
          }
        },
      })
    }
  }
}

impl AuthenticationFiles for LocalAuthenticationFiles {
  fn configured_type(&mut self, name: &str) -> io::Result<EntryKind> {
    let rules = transactions::open_path_directory(Path::new(PAM_DIRECTORY))?;
    let file = transactions::open_path_child(&rules, Path::new(name))?;
    let metadata = transactions::descriptor_metadata(&file)?;
    Ok(EntryKind::from(metadata.st_mode))
  }
}

#[must_use = "this effect does nothing until it is run"]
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
