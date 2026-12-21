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

use console_core_atomic_writes::LocalFiles;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_files::paths::ChildName;
use console_application_files::places::Is;
use console_application_files::unzipping;
use console_core_arguments::{Command, Operands, ValidationError, read};
use console_core_external_programs::LocalPrograms;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_state_machine::{Machine, Transition};
use console_core_temporary_directories::{LocalTemporaryDirectories, create_private};
use console_notifications::saying::Content;

#[path = "files-unzip/extraction.rs"]
mod extraction;
#[path = "files-unzip/seven_zip.rs"]
mod seven_zip;

use extraction::{Destination, Effect, Extraction, Failure, Renamed, Report, State};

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

  use console_operating_system_linux::program_runtime::background_job::queue::WORKER;
  let (archive, fixed) = match (words.first().map(String::as_str), words.as_slice()) {
    (Some(WORKER), [_, source, destination]) => {
      let path = PathBuf::from(source);
      let into = PathBuf::from(destination);

      match (path.parent(), into.parent(), into.file_name()) {
        (Some(parent), Some(other), Some(_)) => match parent.cmp(other) {
          std::cmp::Ordering::Equal => (path, Some(into)),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return ExitCode::FAILURE,
        },
        _ => return ExitCode::FAILURE,
      }
    }
    _ => match archive(&words) {
      Ok(archive) => (archive, None),
      Err(refusal) => {
        let Ok(code) = refusal.print();

        return ExitCode::from(code);
      }
    },
  };

  let holding = match archive.parent().map(Path::to_path_buf) {
    Some(holding) => holding,
    None => {
      eprintln!("files-unzip: {}: nothing holds this", archive.display());
      return ExitCode::FAILURE;
    }
  };

  let named = match archive.file_name().and_then(std::ffi::OsStr::to_str) {
    Some(named) => named,
    None => {
      eprintln!("files-unzip: {}: this names no archive", archive.display());
      return ExitCode::FAILURE;
    }
  };
  let Ok(unpacked) = unpacked(
    Source {
      fixed: fixed.as_deref(),
      archive: &archive,
      name: named,
      folder: &holding,
    },
    |archive_2, staging| LocalPrograms::run(seven_zip::unpack(archive_2, staging)),
  );

  unpacked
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
  let ended = console_core_iteration::iterate(first, |turn| {
    let Transition { state, effects } = turn;
    let mut received = None;

    for effect in effects {
      let Ok(report) = perform(&source, effect, &extract);

      match report {
        Some(outcome) => received = Some(outcome),
        None => {}
      }
    }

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
  });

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
  extract: impl Fn(&Path, &Path) -> Result<(), E>,
) -> Result<Option<Report>, Never> {
  Ok(match effect {
    Effect::Reserve => Some(Report::Reserved(staging_in(archive.folder))),
    Effect::Extract(staging) => {
      let contents = staging.join(extraction::CONTENTS);
      let extracted = LocalFiles::run(console_core_atomic_writes::filesystem::create_directory(
        &contents,
      ))
      .map_err(|fault| fault.to_string())
      .and_then(|()| extract(archive.archive, &contents).map_err(|fault| fault.to_string()));

      Some(Report::Extracted(extracted))
    }
    Effect::Inspect(staging) => {
      let Ok(entries) = inside(&staging);

      Some(Report::Inspected(entries))
    }
    Effect::Publish {
      source,
      destination,
    } => {
      let target = match archive.fixed {
        Some(fixed) => fixed,
        None => &destination,
      };
      let outcome = match LocalFiles::run(console_core_atomic_writes::rename_without_overwriting(
        &source, target,
      )) {
        Ok(()) => Renamed::Published,
        Err(fault) => match fault.kind().cmp(&ErrorKind::AlreadyExists) {
          core::cmp::Ordering::Equal => match archive.fixed {
            None => Renamed::Occupied,
            Some(path) => Renamed::Failed(format!("{} already exists", path.display())),
          },
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
            Renamed::Failed(format!("{}: {fault}", destination.display()))
          }
        },
      };

      Some(Report::Renamed(outcome))
    }
    Effect::Notify(failure) => {
      let Ok(()) = match failure {
        Failure::Detail(why) => notify_failure(archive.name, Why(&why)),
        Failure::Full => {
          console_notifications::LocalNotifications::run(console_notifications::saying::report(
            console_notifications::Application("Files"),
            KIND,
            Content {
              summary: archive.name,
              body: FULL,
            },
          ))
        }
      };

      None
    }
    Effect::Clean(staging) => {
      let Ok(()) = clean(&staging);

      Some(Report::Cleaned)
    }
  })
}

fn clean(staging: &Path) -> Result<(), Never> {
  match LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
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
    let Ok(named) = unzipping::while_unpacking(&label);
    let child = ChildName::new(&named).map_err(io::Error::other)?;
    let candidate = holding.join(child);

    match LocalTemporaryDirectories::run(create_private(&candidate)) {
      Ok(()) => return Ok(candidate),
      Err(fault) => match fault.kind().cmp(&ErrorKind::AlreadyExists) {
        ::core::cmp::Ordering::Equal => {}
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
      },
    }
  }

  Err(io::Error::from(ErrorKind::AlreadyExists))
}

fn inside(unpacking: &Path) -> Result<Vec<(OsString, Is)>, Never> {
  let reading = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(unpacking),
  ) {
    Ok(reading) => reading,
    Err(_unreadable) => return Ok(Vec::new()),
  };

  Ok(
    reading
      .flatten()
      .map(|entry| {
        let name = entry.file_name();
        let is = match console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::metadata(entry.path()),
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
  console_notifications::LocalNotifications::run(console_notifications::saying::report(
    console_notifications::Application("Files"),
    KIND,
    Content {
      summary: &format!("Couldn't unzip {named}"),
      body: why.0,
    },
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::ffi::OsStringExt;

  #[test]
  fn extraction_keeps_existing_names_and_publishes_native_children() -> io::Result<()> {
    let scratch = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("files-unzip"),
    )
    .map_err(io::Error::other)?;
    let first = staging_in(&scratch)?;
    let second = staging_in(&scratch)?;
    assert_ne!(first, second);
    LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      first,
    ))?;
    LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      second,
    ))?;
    let existing = scratch.join("Archive");
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::symbolic_link("does not exist", &existing),
    )?;
    let name = OsString::from_vec(b"wrapper-\xff".to_vec());
    let Ok(code) = unpacked(
      Source {
        fixed: None,
        archive: Path::new("Archive.zip"),
        name: "Archive.zip",
        folder: &scratch,
      },
      |_, staging| {
        let child = ChildName::new(&name).map_err(|fault| fault.to_string())?;
        let wrapper = staging.join(child);
        console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::create_directory(&wrapper),
        )
        .map_err(|fault| fault.to_string())?;
        LocalFiles::run(console_core_atomic_writes::whole(
          &wrapper.join("contents"),
          b"unpacked",
        ))
        .map_err(|fault| fault.to_string())
      },
    );
    assert_eq!(code, ExitCode::SUCCESS);
    let dir = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_directory(&scratch),
    )?;
    assert_eq!(dir.count(), 2);
    let existing_link = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_link(existing),
    )?;
    let bytes = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(scratch.join("Archive 2/contents")),
    )?;
    assert_eq!(existing_link, Path::new("does not exist"));
    assert_eq!(bytes, b"unpacked");
    LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
      scratch,
    ))?;

    Ok(())
  }
}
