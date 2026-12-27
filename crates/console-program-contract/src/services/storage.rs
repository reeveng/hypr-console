//! An opened version is a snapshot. A save checks its base and publishes the
//! new version with its operation receipt before returning. Sync is separate.

use console_core_computer_concepts::{ByteCount, BytePosition};

use console_core_effect::portable::Effect;
use crate::replication::{File, Operation, Version};
use super::Grant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Block(pub u64);

pub trait BlockDevice {
  type Error;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Self::Error>;

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Self::Error>;

  fn flush(&mut self) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to read blocks"]
pub fn read_blocks<P: BlockDevice>(
  start: Block,
  into: &mut [u8],
) -> impl Effect<(), P::Error, P> {
  move |device: &mut P| device.read_blocks(start, into)
}

#[must_use = "run the effect to write blocks"]
pub fn write_blocks<P: BlockDevice>(
  start: Block,
  bytes: &[u8],
) -> impl Effect<(), P::Error, P> {
  move |device: &mut P| device.write_blocks(start, bytes)
}

#[must_use = "run the effect to flush preceding writes"]
pub fn flush<P: BlockDevice>() -> impl Effect<(), P::Error, P> {
  P::flush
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

pub trait FileSystem {
  type Error;

  fn open(&mut self, grant: Grant, file: File, access: Access) -> Result<Opened, Self::Error>;

  fn read(
    &mut self,
    document: Opened,
    offset: BytePosition,
    into: &mut [u8],
  ) -> Result<ByteCount, Self::Error>;

  fn save(
    &mut self,
    operation: Operation,
    base: Opened,
    contents: &[u8],
  ) -> Result<Version, Self::Error>;

  fn rename(&mut self, document: Opened, name: &str) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to open the file"]
pub fn open<P: FileSystem>(
  grant: Grant,
  file: File,
  access: Access,
) -> impl Effect<Opened, P::Error, P> {
  move |provider: &mut P| provider.open(grant, file, access)
}

#[must_use = "run the effect to read the opened version"]
pub fn read<P: FileSystem>(
  document: Opened,
  offset: BytePosition,
  into: &mut [u8],
) -> impl Effect<ByteCount, P::Error, P> {
  move |provider: &mut P| provider.read(document, offset, into)
}

#[must_use = "run the effect to commit the edit"]
pub fn save<P: FileSystem>(
  operation: Operation,
  base: Opened,
  contents: &[u8],
) -> impl Effect<Version, P::Error, P> {
  move |provider: &mut P| provider.save(operation, base, contents)
}

#[must_use = "run the effect to change the document name"]
pub fn rename<P: FileSystem>(document: Opened, name: &str) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.rename(document, name)
}
