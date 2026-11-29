//! Grants a configuration file rooted in an application's XDG directory.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

use console_core_atomic_writes::{ScopedFile, Unwritten};
use console_core_never::Never;
use console_core_places::Base;
use console_program_runtime::configuration::{Error, File};

pub struct ConfigurationFile(ScopedFile);

pub struct RecordLocation<'a> {
  pub application: &'a str,
  pub record: &'a str,
}

pub fn for_user(location: RecordLocation<'_>) -> Result<ConfigurationFile, Error> {
  let Ok(root) = Base::Configuration.ours();
  let directory = root.ok_or(Error::Unavailable)?;
  let application = Leaf::new(location.application)?;
  let record = Leaf::new(location.record)?;

  ConfigurationFile::open(&directory.join(application).join(record))
}

impl ConfigurationFile {
  pub fn open(at: &Path) -> Result<Self, Error> {
    ScopedFile::open(at).map(Self).map_err(|fault| {
      let Ok(mapped) = map_io(fault.kind());
      mapped
    })
  }
}

impl File for ConfigurationFile {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    self.0.read().map_err(|fault| {
      let Ok(mapped) = map_io(fault.kind());
      mapped
    })
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    self.0.replace(bytes).map_err(|fault| {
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
      .filter(|leaf| *leaf == spelling)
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
  match (kind == io::ErrorKind::StorageFull || kind == io::ErrorKind::QuotaExceeded).then_some(())
  {
    Some(()) => Ok(Error::Full),
    None => match (kind == io::ErrorKind::InvalidData).then_some(()) {
      Some(()) => Ok(Error::InvalidData),
      None => Ok(Error::Unavailable),
    },
  }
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
