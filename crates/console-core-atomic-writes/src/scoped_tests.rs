use std::os::unix::process::ExitStatusExt;

use console_application_calculator_configuration::{Error, Format, Request};
use console_program_runtime::configuration;
use rustix::process::{Signal, getpid, kill_process};

use super::tests::{metadata, mkdir, symlink};
use super::*;

type TestWriter = Driven<fn(WriteStep<'_>) -> io::Result<()>>;

type Failure = Box<dyn std::error::Error>;
const OLD: &[u8; 6] = b"CALC\x01D";
const NEW: &[u8; 6] = b"CALC\x01S";
const STAGING: &str = ".console-writing-number-format";

struct Driven<F> {
  file: ScopedFile,
  before: F,
}

impl<F: FnMut(WriteStep<'_>) -> io::Result<()>> configuration::File for Driven<F> {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    ScopedFile::read()
      .run(&mut self.file)
      .map_err(|_| Error::InvalidData)
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    self
      .file
      .replace_with(bytes, &mut self.before)
      .map_err(|fault| match fault {
        Unwritten::Naming(..) => Error::DurabilityUnknown,
        Unwritten::Making(_, cause)
        | Unwritten::Keeping(_, cause)
        | Unwritten::Filling(_, cause)
        | Unwritten::Settling(_, cause)
        | Unwritten::Moving(_, cause) => match cause.kind().cmp(&io::ErrorKind::StorageFull) {
          std::cmp::Ordering::Equal => Error::Full,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Error::Unavailable,
        },
        Unwritten::Cleaning(..) => Error::Unavailable,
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

fn fresh(at: &Path) -> Result<TestWriter, Failure> {
  let file = LocalFiles::run(ScopedFile::open(at))?;
  Ok(Driven {
    file,
    before: uninterrupted,
  })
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
      let file = LocalFiles::run(ScopedFile::open(Path::new(&at)))?;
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

      match wanted.as_str() {
        "complete" => {
          kill_process(getpid(), Signal::KILL)?;
          Err(Failure::from("the writer returned from SIGKILL"))
        }
        _ => Err(Failure::from("the requested checkpoint was not reached")),
      }
    }
    (None, _) => Ok(()),
    (Some(_), Err(fault)) => Err(Failure::from(fault)),
  }
}

#[test]
fn calculator_restarts_after_each_interruption_and_disk_full() -> Result<(), Failure> {
  let temporary = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("calculator-recovery"),
  )?;
  let folder = fixture_directory(&temporary)?;
  let at = folder.join("number-format");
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
    let mut start = fresh(&at)?;
    let initial =
      console_application_calculator_configuration::run(Request::Set(Format::Decimal))
        .run(&mut start)?;
    assert_eq!(initial, Format::Decimal);
    drop(start);

    match step {
      "complete" => {}
      _ => {
        let file = LocalFiles::run(ScopedFile::open(&at))?;
        let before = |current: WriteStep<'_>| {
          interrupt_at(current, step, || Err(io::Error::from(Errno::NOSPC)))
        };
        let mut full = Driven { file, before };
        assert_eq!(
          console_application_calculator_configuration::run(Request::Set(Format::Scientific))
            .run(&mut full),
          Err(disk_error),
          "{step}",
        );
        let mut recovered = fresh(&at)?;
        assert_eq!(
          console_application_calculator_configuration::run(Request::Open).run(&mut recovered),
          Ok(visible)
        );
        assert_no_staging_file(&folder)?;
        let _reset =
          console_application_calculator_configuration::run(Request::Set(Format::Decimal))
            .run(&mut recovered)?;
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

    let mut restarted = fresh(&at)?;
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

  LocalFiles::run(gone(&at))?;
  remove_directory(&folder)?;
  Ok(())
}

#[test]
fn a_scoped_file_retains_its_directory_and_refuses_symlinks() -> Result<(), Failure> {
  let temporary = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("calculator-scope"),
  )?;
  let folder = fixture_directory(&temporary)?;
  let directory = folder.join("calculator");
  let at = directory.join("number-format");
  let mut file = LocalFiles::run(ScopedFile::open(&at))?;
  ScopedFile::replace(OLD).run(&mut file)?;
  let moved = folder.join("moved");
  LocalFiles::run(rename_without_overwriting(&directory, &moved))?;
  mkdir(&directory)?;
  let original = moved.join("number-format");
  symlink(&original, &at)?;
  let mut other = LocalFiles::run(ScopedFile::open(&at))?;
  assert!(matches!(
    ScopedFile::read::<6>().run(&mut other),
    Err(_symlink)
  ));
  assert!(matches!(
    ScopedFile::replace(NEW).run(&mut other),
    Err(Unwritten::Keeping(..))
  ));
  let before = ScopedFile::read().run(&mut file)?;
  assert_eq!(before, Some(*OLD));

  ScopedFile::replace(NEW).run(&mut file)?;
  let after = ScopedFile::read().run(&mut file)?;
  let linked = metadata(&at)?;
  assert_eq!(after, Some(*NEW));
  assert_eq!(FileType::from_raw_mode(linked.st_mode), FileType::Symlink);

  LocalFiles::run(gone(&at))?;
  LocalFiles::run(gone(&original))?;
  remove_directory(&directory)?;
  remove_directory(&moved)?;
  remove_directory(&folder)?;
  Ok(())
}

fn assert_no_staging_file(folder: &Path) -> Result<(), Failure> {
  let at = folder.join(STAGING);

  match metadata(&at) {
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

fn remove_directory(at: &Path) -> io::Result<()> {
  let target = Location::new(at)?;

  rustix::fs::unlinkat(
    &target.directory,
    &target.name,
    rustix::fs::AtFlags::REMOVEDIR,
  )
  .map_err(io::Error::from)
}
