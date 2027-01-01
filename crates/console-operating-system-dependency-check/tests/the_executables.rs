//! Test native executable lookup with Unix process and filesystem fixtures.

#![cfg(unix)]

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::{
  Installed, LocalPrograms, Program, Unprinted, capture_output, installed, provide, provide_with,
};

type Failure = Box<dyn std::error::Error>;

#[test]
fn what_a_program_printed_is_handed_back_and_one_that_cannot_run_says_so() -> Result<(), Failure>
{
  let said = LocalPrograms::run(capture_output(&["sh", "-c", "printf said"]))?;

  assert_eq!(said, "said");
  assert!(matches!(
    LocalPrograms::run(capture_output::<&str, _>(&[])),
    Err(Unprinted::Absent)
  ));
  assert!(matches!(
    LocalPrograms::run(capture_output(&[
      "definitely-not-a-program-anybody-installed"
    ])),
    Err(Unprinted::Unran(..))
  ));

  Ok(())
}

#[test]
fn output_that_is_not_utf8_is_reported_without_replacing_its_bytes() {
  let Ok(arguments) = Program::Sh.arguments(&["-c", "printf '\\377'"]);
  let printed = LocalPrograms::run(capture_output(&arguments));
  let bytes = match &printed {
    Err(Unprinted::NotText(_, fault)) => Some(fault.as_bytes()),
    Ok(_) | Err(Unprinted::Absent | Unprinted::Unran(..)) => None,
  };

  assert_eq!(bytes, Some([0xff].as_slice()), "{printed:?}");
}

#[test]
fn a_program_on_the_path_is_installed() {
  assert_eq!(LocalPrograms::run(installed("sh")), Ok(Installed::Yes));
  assert_eq!(
    LocalPrograms::run(installed("definitely-not-a-program-anybody-installed")),
    Ok(Installed::No)
  );
  assert_eq!(LocalPrograms::run(installed("")), Ok(Installed::No));
}

#[test]
fn a_program_named_by_where_it_is_is_looked_for_there() {
  assert_eq!(LocalPrograms::run(installed("/bin/sh")), Ok(Installed::Yes));
  assert_eq!(
    LocalPrograms::run(installed("/definitely/not/here")),
    Ok(Installed::No)
  );
}

#[test]
fn a_folder_on_the_path_is_not_a_program() {
  assert_eq!(LocalPrograms::run(installed("/")), Ok(Installed::No));
  assert_eq!(
    LocalPrograms::run(installed("/usr/bin/")),
    Ok(Installed::No)
  );
}

#[test]
fn a_file_nobody_can_run_is_not_a_program() -> Result<(), Failure> {
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("installed"),
  )?;
  let at = folder.join("unrunnable");

  console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(&at, b""))?;

  let spelled = at
    .to_str()
    .ok_or(std::io::Error::from(std::io::ErrorKind::InvalidData))?;

  assert_eq!(LocalPrograms::run(installed(spelled)), Ok(Installed::No));
  assert_eq!(
    LocalPrograms::run(provide(&at)).map_err(|fault| fault.kind()),
    Err(std::io::ErrorKind::PermissionDenied)
  );

  LocalFiles::run(filesystem::remove_folder_tree(&folder))?;

  Ok(())
}

#[test]
fn providing_a_symlink_keeps_its_name_and_checks_platform_access() -> Result<(), Failure> {
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("program-symlink"),
  )?;
  let link = folder.join("shell");
  console_operating_system_files_local::transactions::symbolic_link(
    std::path::Path::new("/bin/sh"),
    &link,
  )?;

  let provided = LocalPrograms::run(provide(&link))?;
  assert_eq!(provided, link);
  let denied = LocalPrograms::run(provide_with(&link, |at| {
    assert_eq!(at, link);
    Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
  }));
  assert_eq!(
    denied.map_err(|fault| fault.kind()),
    Err(std::io::ErrorKind::PermissionDenied)
  );

  LocalFiles::run(filesystem::remove_folder_tree(&folder))?;

  Ok(())
}
