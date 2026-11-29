//! Lock and activate the Linux user-service installation.

use std::os::fd::OwnedFd;
use std::path::Path;
use std::{fmt, io};

use console_core_effect::{Cause, Exit, acquire_release};
use console_core_external_programs::Program;
use console_program_runtime::installation;
use rustix::fs::{FlockOperation, Mode, OFlags, flock};

fn systemctl(args: &[&str]) -> io::Result<()> {
  let Ok(mut command) = Program::Systemctl.command();
  let status = command.arg("--user").args(args).status()?;

  match status.success().then_some(()) {
    Some(()) => Ok(()),
    None => Err(io::Error::other(format!(
      "systemctl --user {}: {status}",
      args.join(" ")
    ))),
  }
}

struct UserService<'a, Write> {
  unit: &'a str,
  write: Write,
}

impl<E, Write> installation::Platform for UserService<'_, Write>
where
  E: From<io::Error>,
  Write: FnMut() -> Result<(), E>,
{
  type Error = E;

  fn write(&mut self) -> Result<(), E> {
    (self.write)()
  }

  fn activate(&mut self) -> Result<(), E> {
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--", self.unit])?;
    systemctl(&["restart", "--", self.unit])?;
    systemctl(&["is-active", "--", self.unit]).map_err(E::from)
  }
}

#[doc = "Hold a caller-supplied install lock while writing files and activating a systemd user unit."]
pub fn install_user_service<E>(
  unit: &str,
  at: &Path,
  write: impl FnMut() -> Result<(), E>,
) -> Result<(), E>
where
  E: From<io::Error> + fmt::Display,
{
  let Ok(lock) = acquire_release(
    |_: &mut UserService<'_, _>| -> Result<OwnedFd, E> {
      let file = rustix::fs::open(
        at,
        OFlags::CREATE | OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::RUSR | Mode::WUSR,
      )
      .map_err(io::Error::from)?;
      flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(io::Error::from)?;

      Ok(file)
    },
    |file: OwnedFd, _outcome: &Exit<(), E>| {
      drop(file);

      Ok(())
    },
  );
  let mut platform = UserService { unit, write };
  let outcome = lock.scoped(
    &mut platform,
    |installing, _file| match installation::install(installing) {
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
