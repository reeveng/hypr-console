//! The installer reserves the two low namespace numbers under a unique host
//! prefix. The boot supervisor grants a single writer the authenticated seat's
//! 256 journal sectors and one selector at local block 256. The driver enforces
//! that mapping, bounds each transfer and honors ordered flushes. The host
//! protects the sectors against substitution and rollback. Checksums detect
//! damage. A torn selector stops the mount.
//!
//! Freeze the compact source until Active is durable. Preparing permits only
//! format and idempotent import. Active never consults the old files again.
//! Each journal pass reads at most 256 sectors. Initialization checks the empty
//! extent, imports at most two folders and four files, then reopens once.
//! The supervisor owns the replay index and supplies memory for one volume.

use super::{BlockDevice, Effect, Error, Never, User, Volume};
use crate::{
  files::{directory::Directory, versioned::import},
  login::seat,
};
use console_core_checksums::sha256;
use console_core_computer_concepts::Equality;
use console_program_contract::services::storage::{
  self, Block, BlockReading, BlockSynchronization, BlockWriting,
};
use core::num::NonZeroU64;

pub const HEADER: u64 = 80;
pub const BLOCKS: u64 = 256;
const SELECTOR: Block = Block(BLOCKS);
const EMPTY: [u8; 512] = [0; 512];
const PREPARING: [u8; 8] = *b"COSPRE01";
const ACTIVE: [u8; 8] = *b"COSACT01";

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
  InvalidHeader,
  InvalidSelector,
  MissingSelector,
  Volume(Error),
  Import(import::Failure),
}

impl From<Error> for Failure {
  fn from(error: Error) -> Self {
    Self::Volume(error)
  }
}

struct InvalidRecord;

fn verified<const WIDTH: usize>(
  sector: &[u8; 512],
) -> Result<([u8; 8], [u8; WIDTH]), InvalidRecord> {
  let (body, checksum) = sector.split_last_chunk::<32>().ok_or(InvalidRecord)?;
  let Ok(digest) = sha256::of(body);
  (digest == *checksum).then_some(()).ok_or(InvalidRecord)?;
  let (tag, fields) = body.split_first_chunk().ok_or(InvalidRecord)?;
  let (value, padding) = fields.split_first_chunk().ok_or(InvalidRecord)?;
  EMPTY
    .starts_with(padding)
    .then_some(())
    .ok_or(InvalidRecord)?;
  Ok((*tag, *value))
}

pub fn prefix(header: &[u8; 512]) -> Result<NonZeroU64, Failure> {
  let (tag, bytes) = verified(header).map_err(|InvalidRecord| Failure::InvalidHeader)?;
  (tag == *b"COSVOL01")
    .then_some(())
    .ok_or(Failure::InvalidHeader)?;
  NonZeroU64::new(u64::from_be_bytes(bytes)).ok_or(Failure::InvalidHeader)
}

pub fn owner(user: seat::User) -> Result<User, Never> {
  Ok(match user {
    seat::User::First => User(1),
    seat::User::Second => User(2),
  })
}

pub fn namespace(user: seat::User, prefix: NonZeroU64) -> Result<u128, Never> {
  let Ok(identity) = owner(user);
  Ok(u128::from(prefix.get()).unbounded_shl(64) | identity.0)
}

#[doc = "Translate one local block. The prefix header and the other seat's sectors"]
#[doc = "are outside the grant, including when a caller supplies a large number."]
pub fn sector(user: seat::User, block: Block) -> Result<u64, Failure> {
  let (start, selector) = match user {
    seat::User::First => (88_u64, 81),
    seat::User::Second => (344_u64, 82),
  };

  match block.0.cmp(&BLOCKS) {
    core::cmp::Ordering::Less => start
      .checked_add(block.0)
      .ok_or(Failure::Volume(Error::OutOfRange)),
    core::cmp::Ordering::Equal => Ok(selector),
    core::cmp::Ordering::Greater => Err(Failure::Volume(Error::OutOfRange)),
  }
}

enum Selector {
  Empty,
  Preparing,
  Active,
}

fn read(device: &mut impl BlockDevice, block: Block) -> Result<[u8; 512], Error> {
  let mut sector = EMPTY;
  storage::read_blocks(block, &mut sector)
    .run(device)
    .map_err(|_| Error::Unavailable)?;
  Ok(sector)
}

fn select(device: &mut impl BlockDevice, namespace: u128) -> Result<Selector, Failure> {
  storage::flush().run(device).map_err(|_| Error::Uncertain)?;
  let sector = read(device, SELECTOR)?;

  match Equality::from(sector == EMPTY) {
    Equality::Equal => return Ok(Selector::Empty),
    Equality::Unequal => {}
  }

  let (tag, owner) = verified(&sector).map_err(|InvalidRecord| Failure::InvalidSelector)?;
  (u128::from_be_bytes(owner) == namespace)
    .then_some(())
    .ok_or(Error::WrongNamespace)?;

  match tag {
    PREPARING => Ok(Selector::Preparing),
    ACTIVE => Ok(Selector::Active),
    _ => Err(Failure::InvalidSelector),
  }
}

#[doc = "An active selector lets the supervisor skip loading the compact source."]
#[doc = "Keep the same exclusive grant until mount rechecks the selector and journal."]
#[must_use = "run before loading the legacy directory"]
pub fn active<D: BlockDevice>(
  user: seat::User,
  prefix: NonZeroU64,
) -> impl Effect<Option<()>, Failure, D> {
  move |device: &mut D| {
    let Ok(expected) = namespace(user, prefix);

    let selector = select(device, expected)?;

    match selector {
      Selector::Active => Ok(Some(())),
      Selector::Empty | Selector::Preparing => Ok(None),
    }
  }
}

fn publish(device: &mut impl BlockDevice, namespace: u128, tag: [u8; 8]) -> Result<(), Failure> {
  let mut sector = EMPTY;
  let (body, checksum) = sector
    .split_last_chunk_mut::<32>()
    .ok_or(Failure::InvalidSelector)?;

  for (slot, value) in body
    .iter_mut()
    .zip(tag.into_iter().chain(namespace.to_be_bytes()))
  {
    *slot = value;
  }

  let Ok(hash) = sha256::of(body);
  *checksum = hash;
  storage::write_blocks(SELECTOR, &sector)
    .run(device)
    .map_err(|_| Error::Uncertain)?;
  storage::flush().run(device).map_err(|_| Error::Uncertain)?;
  Ok(())
}

#[doc = "Borrow the grant for replay so an unformatted result can reuse the same device."]
struct Loan<'a, D>(&'a mut D);

impl<D: BlockDevice> BlockReading for Loan<'_, D> {
  type Error = <D as BlockReading>::Error;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Self::Error> {
    storage::read_blocks(start, into).run(self.0)
  }
}

impl<D: BlockDevice> BlockWriting for Loan<'_, D> {
  type Error = <D as BlockReading>::Error;

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Self::Error> {
    storage::write_blocks(start, bytes).run(self.0)
  }
}

impl<D: BlockDevice> BlockSynchronization for Loan<'_, D> {
  type Error = <D as BlockReading>::Error;

  fn flush(&mut self) -> Result<(), Self::Error> {
    storage::flush().run(self.0)
  }
}

fn prepare(
  device: &mut impl BlockDevice,
  namespace: u128,
  source: &Directory,
  owner: User,
) -> Result<(), Failure> {
  let selector = select(device, namespace)?;
  let mut volume = match selector {
    Selector::Active => return Ok(()),
    Selector::Empty => {
      for number in 0..BLOCKS {
        let sector = read(device, Block(number))?;
        (sector == EMPTY)
          .then_some(())
          .ok_or(Failure::MissingSelector)?;
      }

      publish(device, namespace, PREPARING)?;
      Volume::format(Loan(device), namespace, BLOCKS)?
    }
    Selector::Preparing => match Volume::open(Loan(device), namespace, BLOCKS) {
      Ok(recovered) => recovered,
      Err(Error::Unformatted) => Volume::format(Loan(device), namespace, BLOCKS)?,
      Err(error) => return Err(Failure::Volume(error)),
    },
  };

  let _installed = import::directory(owner, source)
    .run(&mut volume)
    .map_err(Failure::Import)?;
  let Ok(Loan(grant)) = volume.into_device();
  publish(grant, namespace, ACTIVE)
}

#[must_use = "run once with the exclusive seat grant before admitting file clients"]
pub fn mount<D: BlockDevice>(
  user: seat::User,
  prefix: NonZeroU64,
  legacy: &Directory,
  mut device: D,
) -> impl Effect<Volume<D>, Failure, ()> {
  move |(): &mut ()| {
    let Ok(identity) = owner(user);
    let Ok(expected) = namespace(user, prefix);
    prepare(&mut device, expected, legacy, identity)?;
    Volume::open(device, expected, BLOCKS).map_err(Failure::Volume)
  }
}
