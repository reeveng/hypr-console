//! Build and run as the developer. Sudo runs only the uinput installer mode.

use std::fmt;
use std::io;
use std::path::Path;
use std::process::{ExitCode, ExitStatus};

use console_core_arguments::{
  Command, Flag, Operands, Presence, Takes, ValidationError, run_main,
};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_input_gamepad::allowing::{
  DEVICE, InstallError, InstallUinputConfiguration, LocalUinputInstaller,
};
use console_operating_system::Effect;
use console_operating_system::files::{RequiredAccess, require_real_access};

const INSTALL: Flag = Flag {
  spelling: "--install",
  takes: Takes::None,
  about: "apply the fixed uinput configuration as root",
};

const COMMAND: Command = Command {
  name: "allow-uinput",
  about: "configure /dev/uinput for the current developer",
  flags: &[INSTALL],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
  Configure,
  Install,
}

#[derive(Debug)]
enum Error {
  Installer(InstallError),
  LocateInstaller(io::Error),
  StartSudo(io::Error),
  SudoExited(ExitStatus),
  Access(io::Error),
}

impl fmt::Display for Error {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Installer(fault) => fault.fmt(to),
      Self::LocateInstaller(fault) => write!(to, "could not locate the installer: {fault}"),
      Self::StartSudo(fault) => write!(to, "could not start sudo: {fault}"),
      Self::SudoExited(status) => write!(to, "sudo ended with {status}"),
      Self::Access(fault) => write!(to, "the current account cannot access {DEVICE}: {fault}"),
    }
  }
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(install) = line.presence(INSTALL);

  Ok(match install {
    Presence::Absent => Request::Configure,
    Presence::Present => Request::Install,
  })
}

fn run(request: Request) -> Result<(), Error> {
  use console_operating_system::files::{Privilege, effective_privilege};
  let Ok(privilege) = effective_privilege();

  match (request, privilege) {
    (Request::Install, _) | (Request::Configure, Privilege::Root) => {
      InstallUinputConfiguration
        .apply()
        .run(&mut LocalUinputInstaller)
        .map_err(Error::Installer)?;

      println!("Configured {DEVICE}.");

      Ok(())
    }
    (Request::Configure, Privilege::Ordinary) => {
      let executable = LocalInternalPrograms
        .current_executable()
        .map_err(Error::LocateInstaller)?;
      let Ok(mut sudo) = Program::Sudo.command_from(Path::new("/usr/bin"));
      let status = console_program_lifetime::Effect::run(
        console_program_lifetime::wait_for_exit(),
        sudo
          .arg("--")
          .arg(executable)
          .arg(INSTALL.spelling)
          .env_clear(),
      )
      .map_err(Error::StartSudo)?;

      run_ordinary(status)
    }
  }
}

fn run_ordinary(status: ExitStatus) -> Result<(), Error> {
  let () = status
    .success()
    .then_some(())
    .ok_or(Error::SudoExited(status))?;

  require_real_access(Path::new(DEVICE), RequiredAccess::ReadWrite).map_err(Error::Access)?;

  println!("The current account can read and write {DEVICE}.");

  Ok(())
}

fn main() -> ExitCode {
  let arguments: Result<Vec<String>, _> = std::env::args_os()
    .skip(1)
    .map(|word| word.into_string())
    .collect();
  let words = match arguments {
    Ok(decoded) => decoded,
    Err(_invalid) => {
      eprintln!("allow-uinput: arguments must be valid UTF-8");

      return ExitCode::from(2);
    }
  };

  let Ok(code) = run_main(&COMMAND, &words, request, run);

  code
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_installer_request_carries_no_operands() {
    assert!(matches!(request(&[]), Ok(Request::Configure)));
    assert!(matches!(
      request(&["--install".to_owned()]),
      Ok(Request::Install)
    ));

    for argument in ["/etc/sudoers", "/bin/sh", "--uid=1001", "--path=/tmp/rule"] {
      assert!(matches!(
        request(&["--install".to_owned(), argument.to_owned()]),
        Err(_refused)
      ));
    }
  }
}
