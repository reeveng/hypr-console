//! Lock and activate the Linux user-service installation.

use std::os::fd::OwnedFd;
use std::path::Path;
use std::{fmt, io};

use console_core_effect::{Cause, Exit, acquire_release};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_program_runtime::{Effect, installation};

use console_operating_system_processes::commands::command_status;

pub trait InstallationServices {
  type Lock;

  fn lock(&mut self, at: &Path) -> io::Result<Self::Lock>;

  fn systemctl(&mut self, args: &[&str]) -> io::Result<()>;
}

pub struct UserSystemd;

impl InstallationServices for UserSystemd {
  type Lock = OwnedFd;

  fn lock(&mut self, at: &Path) -> io::Result<OwnedFd> {
    let file = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::open_user_lock_file(at),
    )?;
    console_operating_system_atomic_writes::filesystem::try_lock().run(&mut &file)?;

    Ok(OwnedFd::from(file))
  }

  fn systemctl(&mut self, args: &[&str]) -> io::Result<()> {
    let Ok(mut command) = Program::Systemctl.command();
    command.arg("--user").args(args);
    let status = command_status(super::USER_SYSTEMD_TIMEOUT).run(&mut command)?;

    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(io::Error::other(format!(
        "systemctl --user {}: {status}",
        args.join(" ")
      ))),
    }
  }
}

struct UserService<'a, S, Write> {
  unit: &'a str,
  services: &'a mut S,
  write: Write,
}

impl<S, E, Write> installation::Platform for UserService<'_, S, Write>
where
  S: InstallationServices,
  E: From<io::Error>,
  Write: FnMut() -> Result<(), E>,
{
  type Error = E;

  fn write(&mut self) -> Result<(), E> {
    (self.write)()
  }

  fn activate(&mut self) -> Result<(), E> {
    self.services.systemctl(&["daemon-reload"])?;
    self.services.systemctl(&["enable", "--", self.unit])?;
    self.services.systemctl(&["restart", "--", self.unit])?;
    self
      .services
      .systemctl(&["is-active", "--", self.unit])
      .map_err(E::from)
  }
}

#[doc = "Hold a caller-supplied install lock while writing files and activating a systemd user unit."]
#[must_use = "this effect does nothing until it is run"]
pub fn install_user_service<ServiceProvider, Failure>(
  unit: &str,
  at: &Path,
  write: impl FnMut() -> Result<(), Failure>,
) -> impl Effect<(), Failure, ServiceProvider>
where
  ServiceProvider: InstallationServices,
  Failure: From<io::Error> + fmt::Display,
{
  move |services: &mut ServiceProvider| install(services, unit, at, write)
}

fn install<S, E>(
  services: &mut S,
  unit: &str,
  at: &Path,
  write: impl FnMut() -> Result<(), E>,
) -> Result<(), E>
where
  S: InstallationServices,
  E: From<io::Error> + fmt::Display,
{
  let Ok(lock) = acquire_release(
    |installing: &mut UserService<'_, S, _>| -> Result<S::Lock, E> {
      installing.services.lock(at).map_err(E::from)
    },
    |file: S::Lock, _outcome: &Exit<(), E>| {
      drop(file);

      Ok(())
    },
  );
  let mut platform = UserService {
    unit,
    services,
    write,
  };
  let outcome = lock.scoped(
    &mut platform,
    |installing, _file| match installation::install().run(installing) {
      Ok(()) => Exit::Success(()),
      Err(installation::Error::Platform(fault)) => Exit::Failure(Cause::Fail(fault)),
      Err(installation::Error::Incomplete) => Exit::Failure(Cause::Fail(E::from(
        io::Error::other("user service installation did not finish"),
      ))),
    },
  );

  match outcome {
    Exit::Success(()) => Ok(()),
    Exit::Failure(Cause::Fail(fault)) => Err(fault),
    Exit::Failure(cause) => Err(E::from(io::Error::other(cause.to_string()))),
  }
}
