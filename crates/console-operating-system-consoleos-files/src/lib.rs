//! [Versioned volumes](versioned) and two-sector configuration grants.
//! A configuration replacement writes the
//! alternate sector and waits for a flush. Reopen checks both sequences and
//! flushes again before exposing a possibly unacknowledged replacement.
//! The checksum detects damage. The volume is trusted for authenticity.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod directory;
pub mod document;
mod journal;
pub mod versioned;

pub use console_operating_system_files::{
  Effect, ReadAt, ReadFailure, ReadProgress, read_exact_at,
};

use console_core_checksums::sha256;
use console_core_computer_concepts::Equality;
use console_program_contract::configuration::{Error, File};
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};

const MAGIC: [u8; 8] = *b"CONF-001";
type Sector = [u8; 512];

struct Record {
  sequence: u64,
  sector: Sector,
}

impl Record {
  fn decode(sector: Sector) -> Result<Option<Self>, Error> {
    match Equality::from(sector == [0; 512]) {
      Equality::Equal => Ok(None),
      Equality::Unequal => {
        let sequence = Self::validated_sequence(&sector)?;
        let record = Self { sequence, sector };
        let _bytes = record.bytes()?;
        Ok(Some(record))
      }
    }
  }

  fn validated_sequence(sector: &Sector) -> Result<u64, Error> {
    let (body, checksum) = sector.split_last_chunk::<32>().ok_or(Error::InvalidData)?;
    let (magic, rest) = body.split_first_chunk::<8>().ok_or(Error::InvalidData)?;
    let bytes = rest.first_chunk::<8>().ok_or(Error::InvalidData)?;
    let Ok(digest) = sha256::of(body);

    match (
      *magic == MAGIC,
      *checksum == digest,
      u64::from_le_bytes(*bytes),
    ) {
      (true, true, sequence @ 1..) => Ok(sequence),
      _ => Err(Error::InvalidData),
    }
  }

  fn encode(sequence: u64, bytes: &[u8]) -> Result<Self, Error> {
    let mut sector = [0; 512];
    let (body, checksum) = sector.split_last_chunk_mut::<32>().ok_or(Error::Full)?;
    let length = u16::try_from(bytes.len()).map_err(|_| Error::Full)?;
    let (header, destination) = body.split_first_chunk_mut::<18>().ok_or(Error::Full)?;
    let fields = MAGIC
      .into_iter()
      .chain(sequence.to_le_bytes())
      .chain(length.to_le_bytes());

    for (place, byte) in header.iter_mut().zip(fields) {
      *place = byte;
    }

    let output = destination.get_mut(..bytes.len()).ok_or(Error::Full)?;
    output
      .iter_mut()
      .zip(bytes)
      .for_each(|(place, byte)| *place = *byte);
    let Ok(digest) = sha256::of(body);
    *checksum = digest;
    Ok(Self { sequence, sector })
  }

  fn bytes(&self) -> Result<&[u8], Error> {
    let data = self.sector.get(16..480).ok_or(Error::InvalidData)?;
    let (length, rest) = data.split_first_chunk::<2>().ok_or(Error::InvalidData)?;
    let count = u16::from_le_bytes(*length);
    let Ok(length_bytes) = console_core_number_conversion::index(count);
    rest.get(..length_bytes).ok_or(Error::InvalidData)
  }
}

pub struct Configuration<D> {
  device: D,
  current: Result<Option<Record>, Error>,
}

impl<D> Configuration<D> {
  pub fn revision(&self) -> Result<Option<u64>, Error> {
    let current = self.current.as_ref().map_err(|error| *error)?;
    Ok(current.as_ref().map(|record| record.sequence))
  }

  pub fn open(mut device: D) -> Result<Self, Error>
  where
    D: BlockReading + BlockSynchronization,
  {
    let mut even = [0; 512];
    let mut odd = [0; 512];
    device
      .read_blocks(Block(0), &mut even)
      .map_err(|_| Error::Unavailable)?;
    device
      .read_blocks(Block(1), &mut odd)
      .map_err(|_| Error::Unavailable)?;
    let current = recover(&mut device, even, odd)?;

    Ok(Self {
      device,
      current: Ok(current),
    })
  }

  fn next_sequence(&self) -> Result<u64, Error> {
    let revision = self.revision()?;

    match revision {
      None => Ok(1),
      Some(previous) => previous.checked_add(1).ok_or(Error::Full),
    }
  }
}

fn recover(
  device: &mut impl BlockSynchronization,
  even: Sector,
  odd: Sector,
) -> Result<Option<Record>, Error> {
  let first = Record::decode(even)?;
  let second = Record::decode(odd)?;
  let selected = select(first, second)?;
  confirm(device, selected)
}

fn confirm(
  device: &mut impl BlockSynchronization,
  selected: Option<Record>,
) -> Result<Option<Record>, Error> {
  match selected {
    None => Ok(None),
    Some(record) => {
      device.flush().map_err(|_| Error::DurabilityUnknown)?;
      Ok(Some(record))
    }
  }
}

#[doc = "Accept only histories reachable by alternating writes, starting in the odd slot."]
fn select(even: Option<Record>, odd: Option<Record>) -> Result<Option<Record>, Error> {
  match (even, odd) {
    (None, None) => Ok(None),
    (None, Some(first @ Record { sequence: 1, .. })) => Ok(Some(first)),
    (Some(a), Some(b)) => latest(a, b).map(Some),
    (None, Some(_)) | (Some(_), None) => Err(Error::InvalidData),
  }
}

fn latest(even: Record, odd: Record) -> Result<Record, Error> {
  let distance = even.sequence.abs_diff(odd.sequence);

  match (even.sequence & 1, odd.sequence & 1, distance) {
    (0, 1, 1) => Ok(core::cmp::max_by_key(even, odd, |record| record.sequence)),
    _ => Err(Error::InvalidData),
  }
}

#[doc = "Only the confirmed record may be observed. An uncertain replacement"]
#[doc = "blocks range reads just as it blocks a full configuration read."]
impl<D> ReadAt for Configuration<D> {
  type Error = Error;

  fn read_at(&mut self, offset: u64, into: &mut [u8]) -> Result<ReadProgress, Error> {
    let current = self.current.as_ref().map_err(|error| *error)?;

    match current {
      None => Ok(ReadProgress::Bytes(0)),
      Some(record) => record.read_range(offset, into),
    }
  }
}

impl Record {
  fn read_range(&self, offset: u64, into: &mut [u8]) -> Result<ReadProgress, Error> {
    use console_core_number_conversion::{checked_index, fixed_index};

    let bytes = self.bytes()?;
    let Ok(length) = fixed_index(bytes.len());
    let start = checked_index(offset.min(length)).map_err(|_wide| Error::InvalidData)?;
    let suffix = bytes.get(start..).ok_or(Error::InvalidData)?;
    let Ok(copied) = fixed_index(suffix.len().min(into.len()));

    for (place, byte) in into.iter_mut().zip(suffix) {
      *place = *byte;
    }

    Ok(ReadProgress::Bytes(copied))
  }
}

impl<D> Configuration<D> {
  fn confirmed<const N: usize>(&self) -> Result<Option<[u8; N]>, Error> {
    let current = self.current.as_ref().map_err(|error| *error)?;

    match current {
      None => Ok(None),
      Some(record) => {
        let bytes = record.bytes()?;
        let value = bytes.try_into().map_err(|_| Error::InvalidData)?;
        Ok(Some(value))
      }
    }
  }
}

impl<D: BlockWriting + BlockSynchronization> File for Configuration<D> {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    self.confirmed()
  }

  #[doc = "A lost completion forbids further writes through this grant until reopen."]
  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    let sequence = self.next_sequence()?;
    let next = Record::encode(sequence, bytes)?;
    self.current = Err(Error::DurabilityUnknown);
    self
      .device
      .write_blocks(Block(sequence & 1), &next.sector)
      .map_err(|_| Error::DurabilityUnknown)?;
    self.device.flush().map_err(|_| Error::DurabilityUnknown)?;
    self.current = Ok(Some(next));
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn slot(sequence: u64) -> Result<Option<Record>, Error> {
    match sequence {
      0 => Ok(None),
      _ => Record::encode(sequence, b"record").map(Some),
    }
  }

  #[test]
  fn only_histories_reachable_by_alternating_writes_can_resume() -> Result<(), Error> {
    let mut histories = [(0, 0); 65];
    let (_, writes) = histories.split_first_mut().ok_or(Error::Full)?;
    let (pairs, _) = writes.as_chunks_mut::<2>();
    let mut previous = 0;

    for ((odd, even), [first, second]) in
      (1_u64..).step_by(2).zip((2_u64..).step_by(2)).zip(pairs)
    {
      *first = (previous, odd);
      *second = (even, odd);
      previous = even;
    }

    verify_histories(&histories)
  }

  fn verify_histories(histories: &[(u64, u64)]) -> Result<(), Error> {
    for a in 0..=64 {
      for b in 0..=64 {
        verify_pair(histories, (a, b))?;
      }
    }

    Ok(())
  }

  #[test]
  fn the_last_sequence_is_readable_without_rollover() -> Result<(), Error> {
    let even = slot(u64::MAX.wrapping_sub(1))?;
    let odd = slot(u64::MAX)?;
    let final_record = select(even, odd)?;
    assert_eq!(final_record.map(|r| r.sequence), Some(u64::MAX));
    Ok(())
  }

  fn verify_pair(histories: &[(u64, u64)], (a, b): (u64, u64)) -> Result<(), Error> {
    let even = slot(a)?;
    let odd = slot(b)?;
    let decision = select(even, odd).map(|record| record.map(|r| r.sequence));

    let expected = match histories.binary_search(&(a, b)) {
      Ok(0) => Ok(None),
      Ok(_) => Ok(Some(a.max(b))),
      Err(_unreachable_pair) => Err(Error::InvalidData),
    };
    assert_eq!(decision, expected, "sectors ({a}, {b})");
    Ok(())
  }

  #[derive(Clone, Copy, PartialEq, Eq)]
  enum Failure {
    None,
    Write,
    Flush,
    LostReply,
  }

  #[derive(Clone)]
  struct Disk {
    durable: [Sector; 2],
    pending: [Sector; 2],
    failure: Failure,
  }

  impl BlockReading for Disk {
    type Error = Error;

    fn read_blocks(&mut self, Block(number): Block, into: &mut [u8]) -> Result<(), Error> {
      let Ok(index) = console_core_number_conversion::index(number);
      let source = self.pending.get(index).ok_or(Error::Unavailable)?;
      let output: &mut Sector = into.try_into().map_err(|_| Error::InvalidData)?;
      *output = *source;
      Ok(())
    }
  }

  impl BlockWriting for Disk {
    type Error = Error;

    fn write_blocks(&mut self, Block(number): Block, bytes: &[u8]) -> Result<(), Error> {
      match self.failure {
        Failure::Write => return Err(Error::Unavailable),
        Failure::None | Failure::Flush | Failure::LostReply => {}
      }

      let Ok(index) = console_core_number_conversion::index(number);
      let output = self.pending.get_mut(index).ok_or(Error::Unavailable)?;
      let sector = bytes.try_into().map_err(|_| Error::InvalidData)?;
      *output = sector;
      Ok(())
    }
  }

  impl BlockSynchronization for Disk {
    type Error = Error;

    fn flush(&mut self) -> Result<(), Error> {
      match self.failure {
        Failure::Flush => Err(Error::Unavailable),
        Failure::LostReply => {
          self.durable = self.pending;
          Err(Error::DurabilityUnknown)
        }
        Failure::None | Failure::Write => {
          self.durable = self.pending;
          Ok(())
        }
      }
    }
  }

  #[test]
  fn positioned_reads_expose_only_confirmed_contents() -> Result<(), Error> {
    let mut store = Configuration::open(Disk {
      durable: [[0; 512]; 2],
      pending: [[0; 512]; 2],
      failure: Failure::None,
    })?;
    let mut bytes = [0; 2];
    assert_eq!(
      read_exact_at(0, &mut bytes).run(&mut store),
      Err(ReadFailure::UnexpectedEof)
    );
    store.replace(b"abcd")?;
    assert_eq!(read_exact_at(1, &mut bytes).run(&mut store), Ok(()));
    assert_eq!(&bytes, b"bc");
    assert_eq!(
      read_exact_at(3, &mut bytes).run(&mut store),
      Err(ReadFailure::UnexpectedEof)
    );
    assert_eq!(&bytes, b"dc");
    assert_eq!(
      read_exact_at(u64::MAX, &mut bytes).run(&mut store),
      Err(ReadFailure::UnexpectedEof)
    );
    store.device.failure = Failure::LostReply;
    assert_eq!(store.replace(b"efgh"), Err(Error::DurabilityUnknown));
    assert_eq!(
      read_exact_at(0, &mut bytes).run(&mut store),
      Err(ReadFailure::Source(Error::DurabilityUnknown))
    );
    assert_eq!(&bytes, b"dc");
    Ok(())
  }

  #[test]
  fn lost_completions_require_recovery_before_reuse() -> Result<(), Error> {
    for (fault, expected) in [
      (Failure::Write, *b"old"),
      (Failure::Flush, *b"old"),
      (Failure::LostReply, *b"new"),
    ] {
      let mut file = Configuration::open(Disk {
        durable: [[0; 512]; 2],
        pending: [[0; 512]; 2],
        failure: Failure::None,
      })?;
      assert_eq!(file.read::<3>(), Ok(None));
      file.replace(b"old")?;
      assert_eq!(file.replace(&[0; 463]), Err(Error::Full));
      assert_eq!(file.read::<4>(), Err(Error::InvalidData));
      file.device.failure = fault;
      assert_eq!(file.replace(b"new"), Err(Error::DurabilityUnknown));
      assert_eq!(file.replace(b"bad"), Err(Error::DurabilityUnknown));
      assert_eq!(file.read::<3>(), Err(Error::DurabilityUnknown));
      let mut disk = file.device;
      disk.pending = disk.durable;
      disk.failure = Failure::Flush;
      let failed = Configuration::open(disk.clone());
      assert!(matches!(failed, Err(Error::DurabilityUnknown)));
      verify_reopened(disk, expected)?;
    }

    Ok(())
  }

  fn verify_reopened(mut disk: Disk, expected: [u8; 3]) -> Result<(), Error> {
    disk.failure = Failure::None;
    let mut restored = Configuration::open(disk)?;
    assert_eq!(restored.read::<3>(), Ok(Some(expected)));
    restored.replace(b"one")?;
    restored.replace(b"two")?;
    let mut reopened = Configuration::open(restored.device)?;
    assert_eq!(reopened.read::<3>(), Ok(Some(*b"two")));
    Ok(())
  }

  #[test]
  fn interrupted_replacement_recovers_text_and_receipt_together() -> Result<(), Error> {
    use document::{DocumentReading, DocumentWriting, Receipt, Revision};
    let first = Revision {
      number: 1,
      text: [b'a'; 64],
    };
    let second = Revision {
      number: 2,
      text: [b'b'; 64],
    };
    let mut store = Configuration::open(Disk {
      durable: [[0; 512]; 2],
      pending: [[0; 512]; 2],
      failure: Failure::None,
    })?;
    assert_eq!(store.save(first), Ok(Receipt::Published));

    for (failure, recovered, receipt) in [
      (Failure::Write, first, Receipt::Published),
      (Failure::Flush, first, Receipt::Published),
      (Failure::LostReply, second, Receipt::Recovered),
    ] {
      let mut live = Configuration::open(store.device.clone())?;
      live.device.failure = failure;
      assert_eq!(live.save(second), Err(Error::DurabilityUnknown));
      let mut disk = live.device;
      disk.failure = Failure::None;
      disk.pending = disk.durable;
      let mut replacement = Configuration::open(disk)?;
      assert_eq!(replacement.reopen(), Ok(Some(recovered)));
      assert_eq!(replacement.save(second), Ok(receipt));
      assert_eq!(replacement.save(second), Ok(Receipt::Recovered));
      assert_eq!(replacement.save(first), Err(Error::InvalidData));
      assert_eq!(
        replacement.save(Revision { number: 2, ..first }),
        Err(Error::InvalidData)
      );
      assert_eq!(replacement.reopen(), Ok(Some(second)));
    }

    Ok(())
  }
}
