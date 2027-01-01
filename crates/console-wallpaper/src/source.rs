//! Where a picture's source comes from, and how it is known to be the one.
//!
//! The artist's loops are not kept in this repository. They are someone else's
//! work, they are twenty megabytes each, and this repository is source and
//! nothing else: the device compiles the programs and it renders the pictures,
//! from a list of addresses and the checksum each one had when it was written
//! down.
//!
//! The checksum is not there to catch a bad download, which curl already
//! refuses. It is there because these are fetched from a site that mirrors
//! someone else's work, and a picture that quietly becomes a different picture
//! is worse than one that fails to arrive. A mismatch stops that one picture
//! and says so, and every other picture is rendered as usual.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Writer, beside};
use console_core_bytes::hex::{self, Case};
use console_core_checksums::sha256;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_device_locations::Locations;
use console_program_lifetime::capture_output;

use crate::Unpainted;

#[derive(Debug, PartialEq, Eq)]
pub enum NameRequestResult {
  Cached,
  Fetched,
  Replaced { wanted: String, found: String },
}

#[must_use = "this effect does nothing until it is run"]
pub fn cache_path<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let ours = console_device_locations::Base::Cache.ours().run(places)?;

    Ok(ours.map(|at| at.join("sky")))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn checksum<Dependency: FileSystem>(at: &Path) -> impl Effect<String, Unpainted, Dependency> {
  move |files: &mut Dependency| {
    let held = filesystem::read(at)
      .run(files)
      .map_err(|fault| Unpainted::Read(at.to_path_buf(), fault))?;
    let Ok(digest) = sha256::of(&held);
    let Ok(encoded) = hex::encode(&digest, Case::Lower);

    Ok(encoded)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChecksumStatus {
  Unspecified,
  Matches,
  Differs { found: String },
}

#[must_use = "this effect does nothing until it is run"]
pub fn verify_checksum<'request, Dependency: FileSystem>(
  at: &'request Path,
  wanted: &'request str,
) -> impl Effect<ChecksumStatus, Unpainted, Dependency> + 'request {
  move |files: &mut Dependency| match wanted {
    "" => Ok(ChecksumStatus::Unspecified),
    _ => {
      let found = checksum(at).run(files)?;

      Ok(match found.cmp(&wanted.trim().to_lowercase()) {
        std::cmp::Ordering::Equal => ChecksumStatus::Matches,
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          ChecksumStatus::Differs { found }
        }
      })
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source<'a> {
  pub from: &'a str,
  pub wanted: &'a str,
}

pub trait SourceServices {
  type Files: FileSystem + Writer;

  fn files(&mut self) -> &mut Self::Files;

  fn download(&mut self, command: &mut Command) -> io::Result<Output>;
}

pub struct LocalSources(LocalFiles);

impl LocalSources {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(LocalFiles))
  }
}

impl SourceServices for LocalSources {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.0
  }

  fn download(&mut self, command: &mut Command) -> io::Result<Output> {
    capture_output().run(command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn get<'request, Dependency: SourceServices>(
  source: Source<'request>,
  into: &'request Path,
) -> impl Effect<NameRequestResult, Unpainted, Dependency> + 'request {
  move |services: &mut Dependency| fetch(source, into, services)
}

fn fetch(
  source: Source<'_>,
  into: &Path,
  services: &mut impl SourceServices,
) -> Result<NameRequestResult, Unpainted> {
  let held = already_there(into, source.wanted, services)?;

  match held {
    Some(result) => Ok(result),
    None => download_into(source, into, services),
  }
}

fn already_there(
  into: &Path,
  wanted: &str,
  services: &mut impl SourceServices,
) -> Result<Option<NameRequestResult>, Unpainted> {
  let Ok(held) = crate::place::file_status(into).run(services.files());

  match held {
    crate::place::FileStatus::File => {
      let status = verify_checksum(into, wanted).run(services.files())?;
      let Ok(result) = cached_or_replaced(wanted, status);

      Ok(Some(result))
    }
    crate::place::FileStatus::Other => Ok(None),
  }
}

fn cached_or_replaced(wanted: &str, status: ChecksumStatus) -> Result<NameRequestResult, Never> {
  Ok(match status {
    ChecksumStatus::Unspecified | ChecksumStatus::Matches => NameRequestResult::Cached,
    ChecksumStatus::Differs { found } => NameRequestResult::Replaced {
      wanted: wanted.to_string(),
      found,
    },
  })
}

fn download_into(
  source: Source<'_>,
  into: &Path,
  services: &mut impl SourceServices,
) -> Result<NameRequestResult, Unpainted> {
  prepare_parent(into, services)?;
  let Ok(part) = beside(into).run(services.files());
  let done = ask(source.from, &part, services)?;
  let checked = accept(source, &part, &done, services)?;

  place_part(&part, into, source.wanted, checked, services)
}

fn prepare_parent(into: &Path, services: &mut impl SourceServices) -> Result<(), Unpainted> {
  match into.parent() {
    Some(holding) => filesystem::create_folders(holding)
      .run(services.files())
      .map_err(|fault| Unpainted::Holding(holding.to_path_buf(), fault)),
    None => Ok(()),
  }
}

fn ask(from: &str, part: &Path, services: &mut impl SourceServices) -> Result<Output, Unpainted> {
  let Ok(mut asking) = Program::Curl.command();

  asking
    .args([
      "--silent",
      "--show-error",
      "--fail",
      "--location",
      "--max-time",
      "600",
    ])
    .arg("--output")
    .arg(part)
    .arg(from);

  services.download(&mut asking).map_err(Unpainted::NoCurl)
}

fn accept(
  Source { from, wanted }: Source<'_>,
  part: &Path,
  done: &Output,
  services: &mut impl SourceServices,
) -> Result<ChecksumStatus, Unpainted> {
  match done.status.code() {
    Some(0) => {}
    ::core::option::Option::None | ::core::option::Option::Some(_) => {
      let Ok(()) = discard(part, services.files());
      let Ok(diagnostic) = crate::diagnostic(&done.stderr);

      return Err(Unpainted::Unfetched(from.to_string(), diagnostic));
    }
  }

  match verify_checksum(part, wanted).run(services.files()) {
    Ok(checked) => Ok(checked),
    Err(fault) => {
      let Ok(()) = discard(part, services.files());

      Err(fault)
    }
  }
}

fn place_part(
  part: &Path,
  into: &Path,
  wanted: &str,
  checked: ChecksumStatus,
  services: &mut impl SourceServices,
) -> Result<NameRequestResult, Unpainted> {
  match checked {
    ChecksumStatus::Unspecified | ChecksumStatus::Matches => {}
    ChecksumStatus::Differs { found } => {
      let Ok(()) = discard(part, services.files());

      return Ok(NameRequestResult::Replaced {
        wanted: wanted.to_string(),
        found,
      });
    }
  }

  match filesystem::rename(part, into).run(services.files()) {
    Ok(()) => Ok(NameRequestResult::Fetched),
    Err(fault) => {
      let Ok(()) = discard(part, services.files());

      Err(Unpainted::Unplaced(into.to_path_buf(), fault))
    }
  }
}

fn discard(path: &Path, files: &mut impl FileSystem) -> Result<(), Never> {
  match filesystem::remove_file(path).run(files) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        console_core_logging::warn!("{} could not be cleaned up: {fault}", path.display());
      }
    },
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  const A_PICTURE: &str = "92b2fa58028958317e408bd84ecfa70f5ee35b121991dbc232c49d166353708b";

  fn scratch(name: &str, holding: &[u8]) -> Result<PathBuf, Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(&format!("wallpaper-{name}")),
    )?;
    let at = folder.join("picture");

    LocalFiles::run(console_operating_system_atomic_writes::whole(&at, holding))?;

    Ok(at)
  }

  #[test]
  fn a_checksum_is_what_sha256sum_would_say() -> Result<(), Box<dyn Error>> {
    let at = scratch("checksum", b"a picture")?;
    let sum = LocalFiles::run(checksum(&at))?;

    assert_eq!(sum, A_PICTURE);

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }

  #[test]
  fn a_file_with_nothing_written_down_about_it_is_taken_on_trust() -> Result<(), Box<dyn Error>> {
    let at = scratch("trusted", b"hers")?;
    let trusted = LocalFiles::run(verify_checksum(&at, ""))?;

    assert_eq!(trusted, ChecksumStatus::Unspecified);

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }

  #[test]
  fn a_file_that_is_not_what_was_written_down_is_not_the_one() -> Result<(), Box<dyn Error>> {
    let at = scratch("changed", b"a different picture")?;
    let the_one = LocalFiles::run(verify_checksum(&at, "0".repeat(64).as_str()))?;

    let found = LocalFiles::run(checksum(&at))?;
    assert_eq!(the_one, ChecksumStatus::Differs { found });

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }

  #[test]
  fn a_source_already_here_and_right_is_held_rather_than_fetched() -> Result<(), Box<dyn Error>> {
    let at = scratch("held", b"a picture")?;
    let got = LocalSources::run(get(
      Source {
        from: "https://example.invalid/never-asked",
        wanted: A_PICTURE,
      },
      &at,
    ))?;

    assert_eq!(got, NameRequestResult::Cached);

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }

  #[test]
  fn a_source_here_that_has_changed_says_so_rather_than_being_used() -> Result<(), Box<dyn Error>>
  {
    let at = scratch("swapped", b"a picture")?;
    let wanted = "0".repeat(64);
    let source = Source {
      from: "https://example.invalid/never-asked",
      wanted: &wanted,
    };
    let got = LocalSources::run(get(source, &at));

    assert!(
      matches!(got, Ok(NameRequestResult::Replaced { .. })),
      "{got:?}"
    );

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&at),
    )?;

    Ok(())
  }
}
