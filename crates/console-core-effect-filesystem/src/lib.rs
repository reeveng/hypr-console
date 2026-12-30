//! Grant-scoped file snapshots and version-checked edits.
#![cfg_attr(not(feature = "host"), no_std)]
#![forbid(unsafe_code)]

use console_core_computer_concepts::{ByteCount, BytePosition};
pub use console_core_effect_platform_error::{
  ArgumentError, Classify, PlatformError, SystemError,
};

mod items;
#[cfg(feature = "host")]
mod native;
use console_core_state_machine::identity::{Grant, Operation};
use console_core_state_machine::portable::Effect;
pub use items::{
  DirectoryEntry, DirectoryListing, Item, ItemCopying, ItemCreating, ItemKind, ItemLookup,
  ItemMoving, ItemRemoving, SaveReceipts, create, duplicate, lookup, move_to, next_child,
  receipt, remove,
};
#[cfg(feature = "host")]
pub use native::{
  LinkResolution, NonblockingFiles, ReadError, open_nonblocking_read, read_bytes, read_text,
};

#[doc = "Stable identity of a file or directory. Always compare both fields together."]
#[doc = "Names and versions can change without invalidating the identity."]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct File {
  pub namespace: u128,
  pub identity: [u8; 16],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
  pub file: File,
  pub revision: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
  Read,
  Edit,
  Transfer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Opened {
  pub grant: Grant,
  pub version: Version,
}

pub trait FileOpening {
  type Error: Classify;

  fn open(&mut self, grant: Grant, file: File, access: Access) -> Result<Opened, Self::Error>;
}

pub trait FileReading {
  type Error: Classify;

  fn read(
    &mut self,
    document: Opened,
    offset: BytePosition,
    into: &mut [u8],
  ) -> Result<ByteCount, Self::Error>;
}

pub trait FileMeasuring {
  type Error: Classify;

  fn length(&mut self, document: Opened) -> Result<ByteCount, Self::Error>;
}

pub trait FileWriting {
  type Error: Classify;

  fn save(
    &mut self,
    operation: Operation,
    base: Opened,
    contents: &[u8],
  ) -> Result<Version, Self::Error>;
}

pub trait FileNaming {
  type Error: Classify;

  fn rename(&mut self, document: Opened, name: &str) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to open the file"]
pub fn open<P: FileOpening>(
  grant: Grant,
  file: File,
  access: Access,
) -> impl Effect<Opened, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .open(grant, file, access)
      .map_err(|source| PlatformError::from(("FileSystem", "open", source)))
  }
}

#[must_use = "run the effect to measure the opened version under its read grant"]
pub fn length<P: FileMeasuring>(
  document: Opened,
) -> impl Effect<ByteCount, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .length(document)
      .map_err(|source| PlatformError::from(("FileSystem", "length", source)))
  }
}

#[must_use = "run the effect to read the opened version"]
pub fn read<P: FileReading>(
  document: Opened,
  offset: BytePosition,
  into: &mut [u8],
) -> impl Effect<ByteCount, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .read(document, offset, into)
      .map_err(|source| PlatformError::from(("FileSystem", "read", source)))
  }
}

#[must_use = "run the effect to commit the edit"]
pub fn save<P: FileWriting>(
  operation: Operation,
  base: Opened,
  contents: &[u8],
) -> impl Effect<Version, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .save(operation, base, contents)
      .map_err(|source| PlatformError::from(("FileSystem", "save", source)))
  }
}

struct Named<'a> {
  method: &'static str,
  component: &'a str,
}

#[must_use = "validate the component and run the operation through its provider"]
fn named<P, A, E: Classify>(
  target: Named<'_>,
  action: impl FnOnce(&mut P, &str) -> Result<A, E>,
) -> impl Effect<A, PlatformError<E>, P> {
  move |provider: &mut P| {
    let Named { method, component } = target;
    console_core_effect_path::validate(component).map_err(
      |console_core_effect_path::InvalidComponent| PlatformError::BadArgument {
        module: "FileSystem",
        method,
        reason: ArgumentError::InvalidComponent,
      },
    )?;
    action(provider, component)
      .map_err(|source| PlatformError::from(("FileSystem", method, source)))
  }
}

#[must_use = "run the effect to change the document name"]
pub fn rename<P: FileNaming>(
  document: Opened,
  name: &str,
) -> impl Effect<(), PlatformError<P::Error>, P> {
  named(
    Named {
      method: "rename",
      component: name,
    },
    move |provider: &mut P, component| provider.rename(document, component),
  )
}

#[doc = "Append one complete record to the granted version. Check authority and base"]
#[doc = "revision at commit. A successful reply identifies the new version of that file."]
pub trait FileAppending {
  type Error: Classify;

  fn append(&mut self, document: Opened, contents: &[u8]) -> Result<Version, Self::Error>;
}

#[must_use = "run the effect to append the record"]
pub fn append<P: FileAppending>(
  document: Opened,
  contents: &[u8],
) -> impl Effect<Version, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .append(document, contents)
      .map_err(|source| PlatformError::from(("FileSystem", "append", source)))
  }
}
