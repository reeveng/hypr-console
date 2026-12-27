//! Grants a configuration file rooted in an application's XDG directory.

#![forbid(unsafe_code)]

use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{LocalFiles, ScopedFile, Unwritten};
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_program_runtime::configuration::{Error, File};

use console_core_effect::portable::Effect;

#[cfg(test)]
mod scoped_tests;

pub struct ConfigurationFile(ScopedFile);

pub struct RecordLocation<'a> {
  pub application: &'a str,
  pub record: &'a str,
}

pub trait Store {
  type Record: File;

  fn user_root(&mut self) -> Result<Option<PathBuf>, Never>;

  fn open(&mut self, at: &Path) -> Result<Self::Record, Error>;
}

pub struct UserStore;

#[must_use = "this effect does nothing until it is run"]
pub fn for_user<SettingsStore: Store>(
  location: RecordLocation<'_>,
) -> impl Effect<SettingsStore::Record, Error, SettingsStore> {
  move |store: &mut SettingsStore| {
    let Ok(root) = store.user_root();
    let directory = root.ok_or(Error::Unavailable)?;
    let application = Leaf::new(location.application)?;
    let record = Leaf::new(location.record)?;

    store.open(&directory.join(application).join(record))
  }
}

impl Store for UserStore {
  type Record = ConfigurationFile;

  fn user_root(&mut self) -> Result<Option<PathBuf>, Never> {
    LocalPlaces::run(Base::Configuration.ours())
  }

  fn open(&mut self, at: &Path) -> Result<Self::Record, Error> {
    LocalFiles::run(ScopedFile::open(at))
      .map(ConfigurationFile)
      .map_err(|fault| {
        let Ok(mapped) = map_io(fault.kind());
        mapped
      })
  }
}

impl File for ConfigurationFile {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    ScopedFile::read().run(&mut self.0).map_err(|fault| {
      let Ok(mapped) = map_io(fault.kind());
      mapped
    })
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    ScopedFile::replace(bytes)
      .run(&mut self.0)
      .map_err(|fault| {
        let Ok(mapped) = map_write(&fault);
        mapped
      })
  }
}

struct Leaf<'a>(&'a OsStr);

impl<'a> Leaf<'a> {
  fn new(name: &'a str) -> Result<Self, Error> {
    let spelling = OsStr::new(name);

    Path::new(spelling)
      .file_name()
      .reject(|leaf| *leaf != spelling)
      .map(Self)
      .ok_or(Error::InvalidData)
  }
}

impl AsRef<Path> for Leaf<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

#[must_use]
fn map_io(kind: io::ErrorKind) -> Result<Error, Never> {
  Ok(
    match (
      kind.cmp(&io::ErrorKind::StorageFull),
      kind.cmp(&io::ErrorKind::QuotaExceeded),
      kind.cmp(&io::ErrorKind::InvalidData),
    ) {
      (Ordering::Equal, _, _) | (_, Ordering::Equal, _) => Error::Full,
      (_, _, Ordering::Equal) => Error::InvalidData,
      (
        Ordering::Less | Ordering::Greater,
        Ordering::Less | Ordering::Greater,
        Ordering::Less | Ordering::Greater,
      ) => Error::Unavailable,
    },
  )
}

#[must_use]
fn map_write(mut fault: &Unwritten) -> Result<Error, Never> {
  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "every iteration descends into one owned cleanup cause, ending at the original write failure"
    )
  )]
  loop {
    match fault {
      Unwritten::Naming(..) => return Ok(Error::DurabilityUnknown),
      Unwritten::Cleaning(_, cause, _) => fault = cause,
      Unwritten::Making(_, cause)
      | Unwritten::Filling(_, cause)
      | Unwritten::Settling(_, cause)
      | Unwritten::Moving(_, cause)
      | Unwritten::Keeping(_, cause) => return map_io(cause.kind()),
    }
  }
}
