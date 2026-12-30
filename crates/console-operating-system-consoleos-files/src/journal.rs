//! An exclusive, initially zeroed grant stores one commit sector followed by
//! its payload sectors. Only commits have a nonzero first byte. A shorter
//! replacement of an abandoned write clears its next header before publishing.
//! Recovery rejects a later commit beyond a hole, even inside abandoned data.
//!
//! The driver checks the live grant on each transfer and bounds waits. It must
//! honor flush ordering. Checksums bind each record to its namespace, physical
//! position and previous commit. The disk is trusted for authenticity and
//! retention. Losing a complete suffix including its last marker is
//! indistinguishable from a crash before that marker was written.

use super::{Effect, Equality, Sector, sha256};
use alloc::vec::Vec;
use console_core_number_conversion::{checked_index, fixed_index};
use console_core_state_machine::Never;
use console_program_contract::services::storage::{self, Block, BlockDevice};
use core::ops::Range;

const MAGIC: [u8; 8] = *b"CVOL-001";
const CLEAR: Sector = [0; 512];
type Digest = [u8; 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Error {
  Full,
  Corrupt,
  Unavailable,
  Uncertain,
  WrongNamespace,
}

#[derive(Clone, Copy)]
struct Cursor {
  header: Block,
  previous: Digest,
}

impl Cursor {
  fn payload(&self, length: u64, limit: Block) -> Result<Range<u64>, Error> {
    let start = self.header.0.checked_add(1).ok_or(Error::Full)?;
    let end = start.checked_add(length.div_ceil(511)).ok_or(Error::Full)?;
    (end <= limit.0).then_some(start..end).ok_or(Error::Full)
  }

  fn encode(&self, namespace: u128, data: &[u8]) -> Result<(Sector, Digest), Error> {
    let mut sector = CLEAR;
    let (body, checksum) = sector.split_last_chunk_mut::<32>().ok_or(Error::Full)?;
    let Ok(length) = fixed_index(data.len());
    let Ok(digest) = sha256::of(data);
    let fields = MAGIC
      .into_iter()
      .chain(namespace.to_le_bytes())
      .chain(length.to_le_bytes())
      .chain(self.header.0.to_le_bytes())
      .chain(self.previous)
      .chain(digest);

    for (place, byte) in body.iter_mut().zip(fields) {
      *place = byte;
    }

    let Ok(hash) = sha256::of(body);
    *checksum = hash;
    Ok((sector, hash))
  }
}

fn verified_length(sector: &Sector, namespace: u128) -> Result<u64, Error> {
  let (body, checksum) = sector.split_last_chunk::<32>().ok_or(Error::Corrupt)?;
  let (magic, metadata) = body.split_first_chunk::<8>().ok_or(Error::Corrupt)?;
  let (owner, fields) = metadata.split_first_chunk::<16>().ok_or(Error::Corrupt)?;
  let length = fields.first_chunk::<8>().ok_or(Error::Corrupt)?;
  let Ok(hash) = sha256::of(body);

  match (
    *magic == MAGIC,
    hash == *checksum,
    u128::from_le_bytes(*owner) == namespace,
  ) {
    (true, true, true) => Ok(u64::from_le_bytes(*length)),
    (true, true, false) => Err(Error::WrongNamespace),
    _ => Err(Error::Corrupt),
  }
}

pub(super) struct Journal<D> {
  pub(super) device: D,
  namespace: u128,
  limit: Block,
  tail: Result<Cursor, Error>,
}

impl<D: BlockDevice> Journal<D> {
  pub(super) fn stage<B>(self, device: B) -> Result<(D, Journal<B>), Never> {
    let journal = Journal {
      device,
      namespace: self.namespace,
      limit: self.limit,
      tail: self.tail,
    };
    Ok((self.device, journal))
  }

  #[doc = "Confirm pending commits before replay. The owner stages replay privately"]
  #[doc = "until open succeeds. Read each sector at most once and allocate only"]
  #[doc = "the current record, after checking its extent against the grant."]
  pub(super) fn open<State>(
    mut device: D,
    namespace: u128,
    blocks: u64,
    state: &mut State,
    mut replay: impl FnMut(&mut State, &[u8]) -> Result<(), Error>,
  ) -> Result<Self, Error> {
    storage::flush()
      .run(&mut device)
      .map_err(|_| Error::Uncertain)?;
    let mut cursor = Cursor {
      header: Block(0),
      previous: [0; 32],
    };
    let mut journal = Self {
      device,
      namespace,
      limit: Block(blocks),
      tail: Err(Error::Uncertain),
    };

    for _ in 0..blocks {
      match Equality::from(cursor.header == journal.limit) {
        Equality::Equal => break,
        Equality::Unequal => {}
      }

      let sector = journal.read(cursor.header)?;

      match Equality::from(sector == CLEAR) {
        Equality::Equal => {
          journal.check_tail(cursor.header)?;
          break;
        }
        Equality::Unequal => {
          let next = journal.recover(cursor, &sector, state, &mut replay)?;
          cursor = next;
        }
      }
    }

    journal.tail = Ok(cursor);
    Ok(journal)
  }

  fn read(&mut self, block: Block) -> Result<Sector, Error> {
    let mut sector = CLEAR;
    storage::read_blocks(block, &mut sector)
      .run(&mut self.device)
      .map_err(|_| Error::Unavailable)?;
    Ok(sector)
  }

  fn check_tail(&mut self, vacant: Block) -> Result<(), Error> {
    let start = vacant.0.checked_add(1).ok_or(Error::Corrupt)?;

    for number in start..self.limit.0 {
      let sector = self.read(Block(number))?;

      match sector.first() {
        Some(0) => {}
        Some(_) | None => return Err(Error::Corrupt),
      }
    }

    Ok(())
  }

  fn recover<State>(
    &mut self,
    cursor: Cursor,
    sector: &Sector,
    state: &mut State,
    replay: &mut impl FnMut(&mut State, &[u8]) -> Result<(), Error>,
  ) -> Result<Cursor, Error> {
    let length = verified_length(sector, self.namespace)?;
    let payload = cursor
      .payload(length, self.limit)
      .map_err(|_| Error::Corrupt)?;
    let next = Block(payload.end);
    let mut remaining = length;
    let mut data = Vec::new();

    for number in payload {
      let source = self.read(Block(number))?;
      let bytes = unpack(&source, remaining)?;
      data.try_reserve(bytes.len()).map_err(|_| Error::Full)?;
      data.extend_from_slice(bytes);
      let Ok(consumed) = fixed_index(bytes.len());
      let outstanding = remaining.checked_sub(consumed).ok_or(Error::Corrupt)?;
      remaining = outstanding;
    }

    match remaining {
      0 => {}
      1.. => return Err(Error::Corrupt),
    }

    let (expected, previous) = cursor.encode(self.namespace, &data)?;

    match Equality::from(expected == *sector) {
      Equality::Unequal => Err(Error::Corrupt),
      Equality::Equal => {
        replay(state, &data)?;
        Ok(Cursor {
          header: next,
          previous,
        })
      }
    }
  }

  fn write(&mut self, block: Block, sector: &Sector) -> Result<(), Error> {
    storage::write_blocks(block, sector)
      .run(&mut self.device)
      .map_err(|_| Error::Uncertain)
  }

  pub(super) fn check_space(&self, data: &[u8]) -> Result<(), Error> {
    let cursor = self.tail?;
    let Ok(length) = fixed_index(data.len());
    cursor.payload(length, self.limit).map(|_| ())
  }

  #[doc = "Preflight the whole extent before writing. A failed transfer keeps"]
  #[doc = "the tail sealed until the owner reopens the exclusive grant."]
  pub(super) fn append(&mut self, data: &[u8]) -> Result<(), Error> {
    let cursor = self.tail?;
    let Ok(length) = fixed_index(data.len());
    let payload = cursor.payload(length, self.limit)?;
    let next = Block(payload.end);
    let (commit, previous) = cursor.encode(self.namespace, data)?;
    self.tail = Err(Error::Uncertain);

    for (number, chunk) in payload.zip(data.chunks(511)) {
      let mut sector = CLEAR;

      for (place, byte) in sector.iter_mut().skip(1).zip(chunk) {
        *place = *byte;
      }

      self.write(Block(number), &sector)?;
    }

    match Equality::from(next == self.limit) {
      Equality::Equal => {}
      Equality::Unequal => self.write(next, &CLEAR)?,
    }

    storage::flush()
      .run(&mut self.device)
      .map_err(|_| Error::Uncertain)?;
    self.write(cursor.header, &commit)?;
    storage::flush()
      .run(&mut self.device)
      .map_err(|_| Error::Uncertain)?;
    self.tail = Ok(Cursor {
      header: next,
      previous,
    });
    Ok(())
  }

  pub(super) fn into_device(self) -> Result<D, Never> {
    Ok(self.device)
  }
}

fn unpack(sector: &Sector, remaining: u64) -> Result<&[u8], Error> {
  let (tag, body) = sector.split_first().ok_or(Error::Corrupt)?;
  let count = checked_index(remaining.min(511)).map_err(|_| Error::Full)?;
  let (bytes, padding) = body.split_at_checked(count).ok_or(Error::Corrupt)?;

  match *tag {
    0 => {}
    1.. => return Err(Error::Corrupt),
  }

  for &byte in padding {
    match byte {
      0 => {}
      1.. => return Err(Error::Corrupt),
    }
  }

  Ok(bytes)
}

#[cfg(test)]
mod tests {
  use super::*;
  use storage::{BlockReading, BlockSynchronization, BlockWriting};

  struct Grant([Sector; 6]);

  impl Grant {
    fn open(self) -> Result<Journal<Self>, Error> {
      Journal::open(self, 42, 6, &mut (), |(), _| Ok(()))
    }

    fn two_records(first: &[u8]) -> Result<Self, Error> {
      let mut journal = Self([CLEAR; 6]).open()?;
      journal.append(first)?;
      journal.append(b"second")?;
      let Ok(grant) = journal.into_device();
      Ok(grant)
    }
  }

  impl BlockReading for Grant {
    type Error = Error;

    fn read_blocks(&mut self, Block(number): Block, into: &mut [u8]) -> Result<(), Error> {
      let index = checked_index(number).map_err(|_| Error::Unavailable)?;
      let source = self.0.get(index).ok_or(Error::Unavailable)?;
      let destination: &mut Sector = into.try_into().map_err(|_| Error::Unavailable)?;
      *destination = *source;
      Ok(())
    }
  }

  impl BlockWriting for Grant {
    type Error = Error;

    fn write_blocks(&mut self, Block(number): Block, data: &[u8]) -> Result<(), Error> {
      let index = checked_index(number).map_err(|_| Error::Unavailable)?;
      let destination = self.0.get_mut(index).ok_or(Error::Unavailable)?;
      let sector = data.try_into().map_err(|_| Error::Unavailable)?;
      *destination = sector;
      Ok(())
    }
  }

  impl BlockSynchronization for Grant {
    type Error = Error;

    fn flush(&mut self) -> Result<(), Error> {
      Ok(())
    }
  }

  #[test]
  fn a_missing_header_cannot_hide_a_later_commit() -> Result<(), Error> {
    let mut disk = Grant::two_records(b"first")?;
    disk.write_blocks(Block(0), &CLEAR)?;
    assert!(matches!(disk.open(), Err(Error::Corrupt)));
    Ok(())
  }

  #[test]
  fn a_complete_record_cannot_be_grafted_onto_another_history() -> Result<(), Error> {
    let Grant([first, data, ..]) = Grant::two_records(b"first")?;
    let mut other = Grant::two_records(b"another")?;
    other.write_blocks(Block(0), &first)?;
    other.write_blocks(Block(1), &data)?;
    assert!(matches!(other.open(), Err(Error::Corrupt)));
    Ok(())
  }

  #[test]
  fn a_short_retry_clears_the_next_marker_and_respects_the_grant() -> Result<(), Error> {
    let mut original = Grant([CLEAR; 6]).open()?;
    original.append(&[75; 2300])?;
    let Ok(mut disk) = original.into_device();
    disk.write_blocks(Block(0), &CLEAR)?;
    let mut retry = disk.open()?;
    assert_eq!(retry.append(&[0; 2556]), Err(Error::Full));
    retry.append(b"new")?;
    let Ok(retried) = retry.into_device();
    let mut records = [b"new".as_slice()].into_iter();
    let mut recovered = Journal::open(retried, 42, 6, &mut records, |expected, record| {
      assert_eq!(Some(record), expected.next());
      Ok(())
    })?;
    assert_eq!(records.next(), None);
    let tail = recovered.tail?;
    assert_eq!(tail.header, Block(2));
    recovered.append(&[71; 1533])?;
    assert_eq!(recovered.append(b""), Err(Error::Full));
    let Ok(filled) = recovered.into_device();
    let _confirmed = filled.open()?;
    Ok(())
  }
}
