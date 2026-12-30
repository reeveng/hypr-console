//! An opened version is a snapshot. A save checks its base and publishes the
//! new version with its operation receipt before returning. Sync is separate.

use console_core_effect::portable::Effect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Block(pub u64);

pub trait BlockReading {
  type Error;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Self::Error>;
}

pub trait BlockWriting {
  type Error;

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Self::Error>;
}

pub trait BlockSynchronization {
  type Error;

  fn flush(&mut self) -> Result<(), Self::Error>;
}

#[doc = "A volume that reads, writes and flushes through one device error type."]
pub trait BlockDevice:
  BlockReading
  + BlockWriting<Error = <Self as BlockReading>::Error>
  + BlockSynchronization<Error = <Self as BlockReading>::Error>
{
}

impl<D> BlockDevice for D where
  D: BlockReading
    + BlockWriting<Error = <D as BlockReading>::Error>
    + BlockSynchronization<Error = <D as BlockReading>::Error>
{
}

#[must_use = "run the effect to read blocks"]
pub fn read_blocks<P: BlockReading>(
  start: Block,
  into: &mut [u8],
) -> impl Effect<(), P::Error, P> {
  move |device: &mut P| device.read_blocks(start, into)
}

#[must_use = "run the effect to write blocks"]
pub fn write_blocks<P: BlockWriting>(start: Block, bytes: &[u8]) -> impl Effect<(), P::Error, P> {
  move |device: &mut P| device.write_blocks(start, bytes)
}

#[must_use = "run the effect to flush preceding writes"]
pub fn flush<P: BlockSynchronization>() -> impl Effect<(), P::Error, P> {
  P::flush
}

pub use console_core_effect::filesystem::{
  Access, DirectoryEntry, DirectoryListing, File, FileAppending, FileNaming, FileOpening,
  FileReading, FileWriting, Item, ItemCopying, ItemCreating, ItemKind, ItemLookup, ItemMoving,
  ItemRemoving, Opened, PlatformError, SaveReceipts, SystemError, Version, append, create,
  duplicate, lookup, move_to, next_child, open, read, receipt, remove, rename, save,
};
