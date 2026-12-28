use std::io::Write;
use std::os::unix::process::ExitStatusExt;

use console_application_calculator_configuration::{Format, RECORD, Request};
use console_core_atomic_writes::fault_injection::{self, WriteStep};
use console_core_atomic_writes::{filesystem, read_bytes};
use rustix::io::Errno;
use rustix::process::{Signal, getpid, kill_process};

use super::*;

type Failure = Box<dyn std::error::Error>;
const OLD: &[u8; 6] = b"CALC\x01D";
const NEW: &[u8; 6] = b"CALC\x01S";
const STAGING: &str = ".console-writing-number-format";

struct Driven<F> {
  file: ConfigurationFile,
  before: F,
}

impl<F: FnMut(WriteStep<'_>) -> io::Result<()>> File for Driven<F> {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    self.file.read()
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    fault_injection::replace(bytes, &mut self.before)
      .run(&mut self.file.0)
      .map_err(|fault| {
        let Ok(mapped) = map_write(&fault);
        mapped
      })
  }
}

#[must_use]
fn stage_name(step: &WriteStep<'_>) -> Result<&'static str, Never> {
  Ok(match step {
    WriteStep::Create => "create",
    WriteStep::Preserve => "preserve",
    WriteStep::Write(_) => "write",
    WriteStep::SyncFile => "sync-file",
    WriteStep::Rename => "rename",
    WriteStep::SyncDirectory => "sync-directory",
  })
}

fn interrupt_at(
  step: WriteStep<'_>,
  wanted: &str,
  stop: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
  let Ok(name) = stage_name(&step);

  match name.cmp(wanted) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ok(()),
    std::cmp::Ordering::Equal => {
      match step {
        WriteStep::Write(file) => file.write_all(b"CAL")?,
        WriteStep::Create
        | WriteStep::Preserve
        | WriteStep::SyncFile
        | WriteStep::Rename
        | WriteStep::SyncDirectory => {}
      }

      stop()
    }
  }
}

#[test]
#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "this subprocess entry owns both the CONSOLE_SCOPED_WRITE_AT fixture path and CONSOLE_SCOPED_WRITE_CUT checkpoint"
  )
)]
fn killed_calculator_writer() -> Result<(), Failure> {
  match (
    std::env::var_os("CONSOLE_SCOPED_WRITE_AT"),
    std::env::var("CONSOLE_SCOPED_WRITE_CUT"),
  ) {
    (Some(at), Ok(wanted)) => {
      let file = UserStore.open(Path::new(&at))?;
      let before = |step: WriteStep<'_>| {
        interrupt_at(step, &wanted, || {
          kill_process(getpid(), Signal::KILL)?;
          Err(io::Error::other("the writer returned from SIGKILL"))
        })
      };
      let mut child = Driven { file, before };
      let _saved =
        console_application_calculator_configuration::run(Request::Set(Format::Scientific))
          .run(&mut child)?;

      check_wanted(&wanted)
    }
    (None, _) => Ok(()),
    (Some(_), Err(fault)) => Err(Failure::from(fault)),
  }
}

#[cfg(test)]
fn check_wanted(wanted: &std::string::String) -> Result<(), Failure> {
  match wanted.as_str() {
    "complete" => {
      kill_process(getpid(), Signal::KILL)?;
      Err(Failure::from("the writer returned from SIGKILL"))
    }
    _ => Err(Failure::from("the requested checkpoint was not reached")),
  }
}

#[test]
fn calculator_restarts_after_each_interruption_and_disk_full() -> Result<(), Failure> {
  let temporary = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("calculator-recovery"),
  )?;
  let folder = LocalFiles::run(filesystem::canonicalize(&temporary))?;
  let at = folder.join(RECORD);
  let executable = std::env::current_exe()?;

  for (step, visible, disk_error) in [
    ("create", Format::Decimal, Error::Full),
    ("preserve", Format::Decimal, Error::Full),
    ("write", Format::Decimal, Error::Full),
    ("sync-file", Format::Decimal, Error::Full),
    ("rename", Format::Decimal, Error::Full),
    (
      "sync-directory",
      Format::Scientific,
      Error::DurabilityUnknown,
    ),
    ("complete", Format::Scientific, Error::Unavailable),
  ] {
    let mut start = UserStore.open(&at)?;
    let initial =
      console_application_calculator_configuration::run(Request::Set(Format::Decimal))
        .run(&mut start)?;
    assert_eq!(initial, Format::Decimal);
    drop(start);

    match step {
      "complete" => {}
      _ => {
        check_disk_error(&folder, &at, step, visible, disk_error)?;
      }
    }

    let Ok(mut command) = console_core_external_programs::command_for(&executable);
    let status = console_core_processes::Effect::run(
      console_core_processes::wait_for_exit(),
      command
        .args([
          "--exact",
          "scoped_tests::killed_calculator_writer",
          "--quiet",
        ])
        .env("CONSOLE_SCOPED_WRITE_AT", &at)
        .env("CONSOLE_SCOPED_WRITE_CUT", step)
        .stdout(std::process::Stdio::null()),
    )?;
    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{step}");

    let mut restarted = UserStore.open(&at)?;
    assert_eq!(
      console_application_calculator_configuration::run(Request::Open).run(&mut restarted),
      Ok(visible),
      "{step}"
    );
    let written = LocalFiles::run(read_bytes(&at))?;
    assert_eq!(
      &written,
      match visible {
        Format::Decimal => OLD,
        Format::Scientific => NEW,
      }
    );
    let saved =
      console_application_calculator_configuration::run(Request::Set(Format::Scientific))
        .run(&mut restarted)?;
    assert_eq!(saved, Format::Scientific);
    assert_no_staging_file(&folder)?;
  }

  LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
  Ok(())
}

#[cfg(test)]
fn check_disk_error(
  folder: &std::path::PathBuf,
  at: &std::path::PathBuf,
  step: &str,
  visible: Format,
  disk_error: Error,
) -> Result<(), Failure> {
  let file = UserStore.open(at)?;
  let before =
    |current: WriteStep<'_>| interrupt_at(current, step, || Err(io::Error::from(Errno::NOSPC)));
  let mut full = Driven { file, before };
  assert_eq!(
    console_application_calculator_configuration::run(Request::Set(Format::Scientific))
      .run(&mut full),
    Err(disk_error),
    "{step}",
  );
  let mut recovered = UserStore.open(at)?;
  assert_eq!(
    console_application_calculator_configuration::run(Request::Open).run(&mut recovered),
    Ok(visible)
  );
  assert_no_staging_file(folder)?;
  let _reset = console_application_calculator_configuration::run(Request::Set(Format::Decimal))
    .run(&mut recovered)?;
  Ok(())
}

fn assert_no_staging_file(folder: &Path) -> Result<(), Failure> {
  let at = folder.join(STAGING);

  match LocalFiles::run(filesystem::link_metadata(&at)) {
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Failure::from(fault)),
    },
    Ok(_unexpected) => Err(Failure::from(format!(
      "staging file remains at {}",
      at.display()
    ))),
  }
}
