//! Unpack one archive into a folder of its own, and stop.
//!
//!     files-unzip ~/Downloads/WickedWhims.zip
//!
//! Files submits a background job with a fixed destination. On recovery an
//! existing destination is a conflict, so a retry cannot publish another copy.
//! Direct invocations still choose an available name alongside the archive.
//!
//! The unpacking happens into a hidden folder beside the archive and the
//! result is renamed into place, which is one rename rather than a folder that
//! fills up while someone watches it. A dot in front is all it takes: the
//! listing does not show what starts with one, so an unzip that dies halfway
//! leaves nothing on the screen to explain.
//!
//! `console_application_files::unzipping` is what decides the names and whether the folder
//! inside the archive is a wrapper to lift away. This is the part that touches
//! the machine.

use console_operating_system_atomic_writes::LocalFiles;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_files::paths::ChildName;
use console_application_files::places::Is;
use console_application_files::unzipping;
use console_core_arguments::{Command, Operands, ValidationError, read};
use console_device_external_programs::LocalPrograms;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_state_machine::{MultiEffectMachine, Transition};
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, create_private};
use console_notifications_client::saying::Content;

#[path = "files-unzip/extraction.rs"]
mod extraction;
#[path = "files-unzip/seven_zip.rs"]
mod seven_zip;

use extraction::{Destination, Effect, Extraction, Failure, FileTask, Renamed, Report, State};

const KIND: &str = "files-unzip";

const FULL: &str = "No free folder name to unzip into.";

const ARCHIVE: [&str; 1] = ["ARCHIVE"];

const COMMAND: Command = Command {
  name: "files-unzip",
  about: "unpack one archive into a folder of its own, and stop",
  flags: &[],
  operands: Operands::Named(&ARCHIVE),
};

fn archive(words: &[String]) -> Result<PathBuf, ValidationError> {
  let read = read(&COMMAND, words);
  let line = read?;
  let operands = line.exactly(ARCHIVE);
  let [archive] = operands?;

  Ok(PathBuf::from(archive))
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(started) = begin(&words);

  match started {
    Start::Ready(request) => {
      let Ok(code) = run(request);

      code
    }
    Start::Stop(code) => code,
  }
}

enum Start {
  Ready(Request),
  Stop(ExitCode),
}

struct Request {
  archive: PathBuf,
  fixed: Option<PathBuf>,
  name: String,
  folder: PathBuf,
}

fn begin(words: &[String]) -> Result<Start, Never> {
  let Ok(found) = worker(words);

  Ok(match found {
    Worker::Job(archive, destination) => {
      let Ok(started) = held(archive, Some(destination));

      started
    }
    Worker::Direct => {
      let Ok(started) = parsed(words);

      started
    }
    Worker::Refused => Start::Stop(ExitCode::FAILURE),
  })
}

enum Worker {
  Job(PathBuf, PathBuf),
  Direct,
  Refused,
}

fn worker(words: &[String]) -> Result<Worker, Never> {
  use console_operating_system::program_runtime::background_job::queue::WORKER;

  Ok(match (words.first().map(String::as_str), words) {
    (Some(WORKER), [_, source, destination]) => {
      let Ok(job) = job_paths(JobPaths {
        source,
        destination,
      });

      job
    }
    (_, _) => Worker::Direct,
  })
}

struct JobPaths<'a> {
  source: &'a String,
  destination: &'a String,
}

fn job_paths(paths: JobPaths<'_>) -> Result<Worker, Never> {
  let source = Path::new(paths.source);
  let destination = Path::new(paths.destination);

  Ok(
    match (
      source.parent(),
      destination.parent(),
      destination.file_name(),
    ) {
      (Some(parent), Some(other), Some(_)) => match parent.cmp(other) {
        std::cmp::Ordering::Equal => Worker::Job(source.to_owned(), destination.to_owned()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Worker::Refused,
      },
      (_, _, _) => Worker::Refused,
    },
  )
}

fn parsed(words: &[String]) -> Result<Start, Never> {
  Ok(match archive(words) {
    Ok(archive) => {
      let Ok(started) = held(archive, None);

      started
    }
    Err(refusal) => {
      let Ok(code) = refusal.print();

      Start::Stop(ExitCode::from(code))
    }
  })
}

fn held(archive: PathBuf, fixed: Option<PathBuf>) -> Result<Start, Never> {
  Ok(match archive.parent().map(Path::to_path_buf) {
    Some(folder) => {
      let Ok(started) = named(Held {
        archive,
        fixed,
        folder,
      });

      started
    }
    None => {
      eprintln!("files-unzip: {}: nothing holds this", archive.display());

      Start::Stop(ExitCode::FAILURE)
    }
  })
}

struct Held {
  archive: PathBuf,
  fixed: Option<PathBuf>,
  folder: PathBuf,
}

fn named(held: Held) -> Result<Start, Never> {
  Ok(
    match held.archive.file_name().and_then(std::ffi::OsStr::to_str) {
      Some(name) => Start::Ready(Request {
        name: name.to_string(),
        archive: held.archive,
        fixed: held.fixed,
        folder: held.folder,
      }),
      None => {
        eprintln!(
          "files-unzip: {}: this names no archive",
          held.archive.display()
        );

        Start::Stop(ExitCode::FAILURE)
      }
    },
  )
}

fn run(request: Request) -> Result<ExitCode, Never> {
  let Ok(code) = unpacked(
    Source {
      fixed: request.fixed.as_deref(),
      archive: &request.archive,
      name: &request.name,
      folder: &request.folder,
    },
    |archive, staging| LocalPrograms::run(seven_zip::unpack(archive, staging)),
  );

  Ok(code)
}

struct Source<'a> {
  fixed: Option<&'a Path>,
  archive: &'a Path,
  name: &'a str,
  folder: &'a Path,
}

fn unpacked<E: std::fmt::Display>(
  source: Source<'_>,
  extract: impl Fn(&Path, &Path) -> Result<(), E>,
) -> Result<ExitCode, Never> {
  let Ok(stem) = unzipping::named_for(source.name);
  let Ok(first) = Extraction::initial_transition(
    &Destination {
      folder: source.folder,
      stem: &stem,
    },
    None,
  );
  let ended = console_core_iteration::iterate(first, |turn| step(&source, turn, &extract));

  finished(ended)
}

fn step<'a, E: std::fmt::Display>(
  source: &Source<'_>,
  turn: Transition<State<'a>, Effect>,
  extract: &impl Fn(&Path, &Path) -> Result<(), E>,
) -> Result<Step<Transition<State<'a>, Effect>, ExitCode>, Never> {
  let Transition { state, effects } = turn;
  let mut received = None;

  for effect in effects {
    let Ok(report) = perform(source, effect, extract);

    match report {
      Some(outcome) => received = Some(outcome),
      None => {}
    }
  }

  advanced(state, received)
}

fn advanced(
  state: State<'_>,
  received: Option<Report>,
) -> Result<Step<Transition<State<'_>, Effect>, ExitCode>, Never> {
  Ok(match (state, received) {
    (State::Finished(code), _) => Step::Halt(code),
    (waiting, Some(report)) => {
      let Ok(next) = Extraction::transition(waiting, report);

      Step::Again(next)
    }
    (_, None) => {
      eprintln!("files-unzip: extraction did not finish");

      Step::Halt(ExitCode::FAILURE)
    }
  })
}

fn finished(ended: Result<ExitCode, impl std::fmt::Display>) -> Result<ExitCode, Never> {
  Ok(match ended {
    Ok(code) => code,
    Err(fault) => {
      eprintln!("files-unzip: {fault}");

      ExitCode::FAILURE
    }
  })
}

fn perform<E: std::fmt::Display>(
  archive: &Source<'_>,
  effect: Effect,
  extract: &impl Fn(&Path, &Path) -> Result<(), E>,
) -> Result<Option<Report>, Never> {
  match effect {
    Effect::File(task) => file_report(archive, task, extract).map(Some),
    Effect::Notify(failure) => {
      let Ok(()) = told(archive, failure);

      Ok(None)
    }
  }
}

fn file_report<E: std::fmt::Display>(
  archive: &Source<'_>,
  task: FileTask,
  extract: &impl Fn(&Path, &Path) -> Result<(), E>,
) -> Result<Report, Never> {
  Ok(match task {
    FileTask::Reserve => Report::Reserved(staging_in(archive.folder)),
    FileTask::Extract(staging) => Report::Extracted(run_extract(archive, &staging, extract)),
    FileTask::Inspect(staging) => {
      let Ok(entries) = inside(&staging);

      Report::Inspected(entries)
    }
    FileTask::Publish {
      source,
      destination,
    } => {
      let Ok(renamed) = publish_name(archive, &source, &destination);

      Report::Renamed(renamed)
    }
    FileTask::Clean(staging) => {
      let Ok(()) = clean(&staging);

      Report::Cleaned
    }
  })
}

fn run_extract<E: std::fmt::Display>(
  archive: &Source<'_>,
  staging: &Path,
  extract: &impl Fn(&Path, &Path) -> Result<(), E>,
) -> Result<(), Failure> {
  let contents = staging.join(extraction::CONTENTS);

  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_directory(
    &contents,
  ))
  .map_err(|fault| Failure::Detail(fault.to_string()))?;

  extract(archive.archive, &contents).map_err(|fault| Failure::Detail(fault.to_string()))
}

fn publish_name(
  archive: &Source<'_>,
  source: &Path,
  destination: &Path,
) -> Result<Renamed, Never> {
  let target = match archive.fixed {
    Some(fixed) => fixed,
    None => destination,
  };

  match LocalFiles::run(console_operating_system_atomic_writes::rename_without_overwriting(
    source, target,
  )) {
    Ok(()) => Ok(Renamed::Published),
    Err(fault) => rename_fault(archive, destination, fault),
  }
}

fn rename_fault(
  archive: &Source<'_>,
  destination: &Path,
  fault: io::Error,
) -> Result<Renamed, Never> {
  Ok(match fault.kind().cmp(&ErrorKind::AlreadyExists) {
    core::cmp::Ordering::Equal => match archive.fixed {
      None => Renamed::Occupied,
      Some(path) => Renamed::Failed(format!("{} already exists", path.display())),
    },
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
      Renamed::Failed(format!("{}: {fault}", destination.display()))
    }
  })
}

fn told(archive: &Source<'_>, failure: Failure) -> Result<(), Never> {
  match failure {
    Failure::Detail(why) => notify_failure(archive.name, Why(&why)),
    Failure::Full => console_notifications_client::LocalNotifications::run(
      console_notifications_client::saying::report(
        console_notifications_client::Application("Files"),
        KIND,
        Content {
          summary: archive.name,
          body: FULL,
        },
      ),
    ),
  }
}

fn clean(staging: &Path) -> Result<(), Never> {
  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
    staging,
  )) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        eprintln!("files-unzip: cleaning up {}: {fault}", staging.display())
      }
    },
  }

  Ok(())
}

fn staging_in(holding: &Path) -> io::Result<PathBuf> {
  let process = std::process::id();

  for attempt in 1..=unzipping::TRIES {
    let label = format!("{process}-{attempt}");
    let made = candidate(holding, &label)?;

    match made {
      Some(path) => return Ok(path),
      None => {}
    }
  }

  Err(io::Error::from(ErrorKind::AlreadyExists))
}

fn candidate(holding: &Path, label: &str) -> io::Result<Option<PathBuf>> {
  let Ok(named) = unzipping::while_unpacking(label);
  let child = ChildName::new(&named).map_err(io::Error::other)?;
  let path = holding.join(child);

  match LocalTemporaryDirectories::run(create_private(&path)) {
    Ok(()) => Ok(Some(path)),
    Err(fault) => collision(fault),
  }
}

fn collision(fault: io::Error) -> io::Result<Option<PathBuf>> {
  match fault.kind().cmp(&ErrorKind::AlreadyExists) {
    ::core::cmp::Ordering::Equal => Ok(None),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
  }
}

fn inside(unpacking: &Path) -> Result<Vec<(OsString, Is)>, Never> {
  let reading = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(unpacking),
  ) {
    Ok(reading) => reading,
    Err(_unreadable) => return Ok(Vec::new()),
  };

  Ok(
    reading
      .flatten()
      .map(|entry| {
        let name = entry.file_name();
        let is = match console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::filesystem::metadata(entry.path()),
        ) {
          Ok(metadata) => Is::from(metadata.is_dir()),
          Err(_unavailable) => Is::AFile,
        };

        (name, is)
      })
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Why<'a>(&'a str);

fn notify_failure(named: &str, why: Why<'_>) -> Result<(), Never> {
  console_notifications_client::LocalNotifications::run(
    console_notifications_client::saying::report(
      console_notifications_client::Application("Files"),
      KIND,
      Content {
        summary: &format!("Couldn't unzip {named}"),
        body: why.0,
      },
    ),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::ffi::OsStringExt;

  #[test]
  fn extraction_keeps_existing_names_and_publishes_native_children() -> io::Result<()> {
    let scratch = scratch_dir()?;
    two_stagings(&scratch)?;
    let code = publish_native(&scratch)?;
    assert_eq!(code, ExitCode::SUCCESS);
    confirm(&scratch)?;
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      scratch,
    ))?;

    Ok(())
  }

  fn scratch_dir() -> io::Result<PathBuf> {
    console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("files-unzip"),
    )
    .map_err(io::Error::other)
  }

  fn two_stagings(scratch: &Path) -> io::Result<()> {
    let first = staging_in(scratch)?;
    let second = staging_in(scratch)?;
    assert_ne!(first, second);
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      first,
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      second,
    ))?;

    Ok(())
  }

  fn publish_native(scratch: &Path) -> io::Result<ExitCode> {
    let existing = scratch.join("Archive");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link("does not exist", &existing),
    )?;
    let name = OsString::from_vec(b"wrapper-\xff".to_vec());
    let Ok(code) = unpacked(
      Source {
        fixed: None,
        archive: Path::new("Archive.zip"),
        name: "Archive.zip",
        folder: scratch,
      },
      |_, staging| plant(staging, &name),
    );

    Ok(code)
  }

  fn plant(staging: &Path, name: &OsString) -> io::Result<()> {
    let child = ChildName::new(name).map_err(io::Error::other)?;
    let wrapper = staging.join(child);
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&wrapper),
    )?;

    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &wrapper.join("contents"),
      b"unpacked",
    ))
    .map_err(io::Error::other)
  }

  fn confirm(scratch: &Path) -> io::Result<()> {
    let dir = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_directory(scratch),
    )?;
    assert_eq!(dir.count(), 2);
    let existing_link = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_link(scratch.join("Archive")),
    )?;
    let bytes = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(scratch.join("Archive 2/contents")),
    )?;
    assert_eq!(existing_link, Path::new("does not exist"));
    assert_eq!(bytes, b"unpacked");

    Ok(())
  }
}
