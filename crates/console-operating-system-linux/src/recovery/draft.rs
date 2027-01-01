//! Account-local recovery copies. A live slot holds an exclusive nonblocking
//! lock through inspection, publication and retirement. Each slot has a single
//! staging name, so crashes cannot leave an unbounded trail of partial copies.
//! Identity and receipt are part of the checksummed record. Permission comes
//! from the host account and the live lock, never from a saved item identifier.

use super::EntryName;
use console_operating_system_atomic_writes::{
  LocalFiles, filesystem, gone, read_bounded_bytes, run_shared, sync_parent_directory,
};
use console_core_checksums::sha256;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_device_locations::{Base, LocalPlaces, Locations};
use console_core_randomness::{Randomness, SystemRandomness};
use std::cmp::Ordering;
use std::fs::{File, Metadata, TryLockError};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const SLOTS: u8 = 16;
pub const MAX_BYTES: u32 = 1_048_576;
const MAX_RECORD: u32 = 1_048_704;
const VERSION: &[u8; 8] = b"CNSDRF01";

pub(super) fn check_length(bytes: &[u8]) -> io::Result<()> {
  let Ok(length) = fixed_index(bytes.len());
  (length <= u64::from(MAX_BYTES))
    .then_some(())
    .ok_or_else(|| io::Error::from(ErrorKind::FileTooLarge))
}

pub struct Drafts {
  root: PathBuf,
  account: u32,
  identity: [u8; 32],
}

pub struct Recovered {
  pub slot: Slot,
  pub bytes: Vec<u8>,
  pub modified: SystemTime,
}

pub struct Slot {
  claim: Claim,
  item: u128,
  writer: u128,
  state: State,
}

struct Claim {
  path: PathBuf,
  number: u8,
  account: u32,
  identity: [u8; 32],
  lock: File,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Receipt {
  revision: u64,
  digest: [u8; 32],
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reuse {
  Active,
  Released,
}

enum State {
  Current(Option<Receipt>),
  Confirming(Receipt),
  Retiring,
  Retired,
}

enum Occupancy {
  Vacant,
  Taken,
}

fn nonce() -> io::Result<u128> {
  let mut bytes = [0; 16];
  SystemRandomness.fill(&mut bytes)?;
  Ok(u128::from_le_bytes(bytes))
}

fn sync_parent(path: &Path) -> io::Result<()> {
  LocalFiles::run(sync_parent_directory(path)).map_err(io::Error::other)
}

fn private(metadata: &Metadata, account: u32) -> io::Result<()> {
  ((metadata.uid(), metadata.mode() & 0o077) == (account, 0))
    .then_some(())
    .ok_or_else(|| io::Error::from(ErrorKind::PermissionDenied))
}

fn private_file(metadata: &Metadata, account: u32) -> io::Result<()> {
  private(metadata, account)?;
  ((metadata.is_file(), metadata.nlink()) == (true, 1))
    .then_some(())
    .ok_or_else(|| io::Error::from(ErrorKind::PermissionDenied))
}

fn directory(path: &Path, account: u32) -> io::Result<()> {
  let metadata = LocalFiles::run(filesystem::link_metadata(path))?;
  private(&metadata, account)?;
  metadata
    .is_dir()
    .then_some(())
    .ok_or_else(|| io::Error::from(ErrorKind::NotADirectory))
}

impl Drafts {
  #[doc = "Resolve an application's private area. No files are created until the first reservation."]
  pub fn open(application: &str) -> io::Result<Self> {
    let Ok(ours) = LocalPlaces::run(Base::State.ours());
    let root = ours.ok_or_else(|| io::Error::other("No account state directory"))?;
    Self::under(&root, application)
  }

  #[doc = "Use an absolute, caller-supplied state directory, including isolated test roots."]
  pub fn under(base: &Path, application: &str) -> io::Result<Self> {
    base
      .is_absolute()
      .then_some(())
      .ok_or(ErrorKind::InvalidInput)?;
    let name = EntryName::application(application)?;
    let Ok(account) = LocalPlaces.user_id();
    let Ok(identity) = sha256::of(application.as_bytes());
    Ok(Self {
      root: base.join("drafts").join(name),
      account,
      identity,
    })
  }

  pub fn reserve(&self) -> io::Result<Slot> {
    self.prepare_directory()?;

    for number in 0..SLOTS {
      let available = self.vacant(number)?;

      match available {
        Some(claim) => return Slot::new(claim),
        None => continue,
      }
    }

    Err(io::Error::new(
      ErrorKind::StorageFull,
      "All recovery slots are occupied",
    ))
  }

  fn prepare_directory(&self) -> io::Result<()> {
    LocalFiles::run(filesystem::create_private_folders(&self.root))?;
    directory(&self.root, self.account)?;
    sync_parent(&self.root)?;
    let parent = self.root.parent().ok_or(ErrorKind::InvalidInput)?;
    sync_parent(parent)
  }

  fn vacant(&self, number: u8) -> io::Result<Option<Claim>> {
    let Ok(path) = self.path(number);
    let occupancy = Self::occupancy(&path)?;

    match occupancy {
      Occupancy::Taken => Ok(None),
      Occupancy::Vacant => self.claim(number, path).and_then(|held| {
        held
          .map(Claim::check_vacancy)
          .transpose()
          .map(Option::flatten)
      }),
    }
  }

  fn path(&self, number: u8) -> Result<PathBuf, Never> {
    let Ok(name) = EntryName::draft(number);
    Ok(self.root.join(name))
  }

  fn occupancy(path: &Path) -> io::Result<Occupancy> {
    LocalFiles::run(filesystem::link_metadata(path))
      .map(|_| Occupancy::Taken)
      .or_else(|fault| filesystem::missing_is_gone(fault).map(|()| Occupancy::Vacant))
  }

  fn claim(&self, number: u8, path: PathBuf) -> io::Result<Option<Claim>> {
    let lock = LocalFiles::run(filesystem::open_nonblocking_lock_file(
      &path.with_extension("lock"),
    ))?;

    match run_shared(filesystem::try_lock(), &lock) {
      Ok(()) => {}
      Err(TryLockError::WouldBlock) => return Ok(None),
      Err(TryLockError::Error(fault)) => return Err(fault),
    }

    let claim = Claim {
      path,
      number,
      account: self.account,
      identity: self.identity,
      lock,
    };
    claim.validate()?;
    Ok(Some(claim))
  }

  #[doc = "Each recovered draft retains its own lease. An unreadable slot cannot hide a valid sibling."]
  pub fn discover(&self) -> io::Result<Vec<io::Result<Recovered>>> {
    match directory(&self.root, self.account) {
      Ok(()) => {}
      Err(fault) => return filesystem::missing_is_gone(fault).map(|()| Vec::new()),
    }

    let mut found = Vec::new();

    for number in 0..SLOTS {
      found.extend(self.recover(number).transpose());
    }

    found.sort_by_key(|draft| {
      std::cmp::Reverse(match draft {
        Ok(recovered) => Some(recovered.modified),
        Err(_reported_separately) => None,
      })
    });
    Ok(found)
  }

  fn recover(&self, number: u8) -> io::Result<Option<Recovered>> {
    let Ok(path) = self.path(number);
    let occupancy = Self::occupancy(&path)?;

    match occupancy {
      Occupancy::Vacant => Ok(None),
      Occupancy::Taken => self
        .claim(number, path)
        .and_then(|held| held.map(Claim::recover).transpose().map(Option::flatten)),
    }
  }
}

struct Record {
  item: u128,
  receipt: Receipt,
  bytes: Vec<u8>,
  modified: SystemTime,
}

fn take<const N: usize>(source: &mut &[u8]) -> io::Result<[u8; N]> {
  let (field, rest) = source
    .split_first_chunk::<N>()
    .ok_or(ErrorKind::InvalidData)?;
  *source = rest;
  Ok(*field)
}

impl Claim {
  fn check_vacancy(self) -> io::Result<Option<Self>> {
    let occupancy = Drafts::occupancy(&self.path)?;

    match occupancy {
      Occupancy::Vacant => Ok(Some(self)),
      Occupancy::Taken => Ok(None),
    }
  }

  fn recover(self) -> io::Result<Option<Recovered>> {
    let saved = self.read()?;
    let record = match saved {
      Some(entry) => entry,
      None => return Ok(None),
    };

    sync_parent(&self.path)?;
    let writer = nonce()?;
    Ok(Some(Recovered {
      slot: Slot {
        claim: self,
        item: record.item,
        writer,
        state: State::Current(Some(record.receipt)),
      },
      bytes: record.bytes,
      modified: record.modified,
    }))
  }

  fn validate(&self) -> io::Result<()> {
    let parent = self.path.parent().ok_or(ErrorKind::InvalidInput)?;
    directory(parent, self.account)?;
    let held = run_shared(filesystem::file_metadata(), &self.lock)?;
    private_file(&held, self.account)?;
    let active = LocalFiles::run(filesystem::link_metadata(self.path.with_extension("lock")))?;
    ((active.dev(), active.ino()) == (held.dev(), held.ino()))
      .then_some(())
      .ok_or_else(|| io::Error::from(ErrorKind::PermissionDenied))
  }

  fn read(&self) -> io::Result<Option<Record>> {
    let meta = match LocalFiles::run(filesystem::link_metadata(&self.path)) {
      Ok(meta) => meta,
      Err(fault) => return filesystem::missing_is_gone(fault).map(|()| None),
    };
    private_file(&meta, self.account)?;
    let modified = meta.modified()?;
    let encoded = LocalFiles::run(read_bounded_bytes(&self.path, MAX_RECORD))?;
    let (body, digest) = encoded
      .split_last_chunk::<32>()
      .ok_or(ErrorKind::InvalidData)?;
    let Ok(actual) = sha256::of(body);
    (actual == *digest)
      .then_some(())
      .ok_or(ErrorKind::InvalidData)?;
    let mut fields = body;
    let version = take::<8>(&mut fields)?;
    (version == *VERSION)
      .then_some(())
      .ok_or(ErrorKind::Unsupported)?;
    let owner = take(&mut fields)?;
    let account = u32::from_le_bytes(owner);
    let identity = take::<32>(&mut fields)?;
    let [number] = take(&mut fields)?;
    ((account, identity, number) == (self.account, self.identity, self.number))
      .then_some(())
      .ok_or(ErrorKind::PermissionDenied)?;
    let identifier = take(&mut fields)?;
    let item = u128::from_le_bytes(identifier);
    let _writer = take::<16>(&mut fields)?;
    let serial = take(&mut fields)?;
    let revision = u64::from_le_bytes(serial);
    let size = take(&mut fields)?;
    let length = u32::from_le_bytes(size);
    let Ok(remaining) = fixed_index(fields.len());
    (u64::from(length) == remaining)
      .then_some(())
      .ok_or(ErrorKind::InvalidData)?;
    (length <= MAX_BYTES)
      .then_some(())
      .ok_or(ErrorKind::InvalidData)?;
    (revision != 0)
      .then_some(())
      .ok_or(ErrorKind::InvalidData)?;
    Ok(Some(Record {
      item,
      receipt: Receipt {
        revision,
        digest: actual,
      },
      bytes: fields.to_vec(),
      modified,
    }))
  }

  fn check(&self, expected: Option<Receipt>) -> io::Result<()> {
    self.validate()?;
    let saved = self.read()?;
    let current = saved.map(|record| record.receipt);
    (expected == current)
      .then_some(())
      .ok_or(io::Error::from(ErrorKind::PermissionDenied))
  }
}

impl Slot {
  fn new(claim: Claim) -> io::Result<Self> {
    let item = nonce()?;
    let writer = nonce()?;
    Ok(Self {
      claim,
      item,
      writer,
      state: State::Current(None),
    })
  }

  pub(super) fn reuse(&mut self) -> io::Result<Reuse> {
    match self.state {
      State::Current(_) | State::Confirming(_) => Ok(Reuse::Active),
      State::Retiring | State::Retired => {
        self.retire()?;
        Ok(Reuse::Released)
      }
    }
  }

  pub fn id(&self) -> Result<u128, Never> {
    Ok(self.item)
  }

  fn confirm(&mut self) -> io::Result<Option<Receipt>> {
    match self.state {
      State::Current(expected) => {
        self.claim.check(expected)?;
        Ok(expected)
      }
      State::Confirming(receipt) => {
        self.claim.check(Some(receipt))?;
        sync_parent(&self.claim.path)?;
        self.state = State::Current(Some(receipt));
        Ok(Some(receipt))
      }
      State::Retiring | State::Retired => Err(io::Error::from(ErrorKind::PermissionDenied)),
    }
  }

  pub fn publish(&mut self, bytes: &[u8]) -> io::Result<()> {
    check_length(bytes)?;

    match self.state {
      State::Confirming(previous) => self.resume(previous, bytes),
      State::Current(_) | State::Retiring | State::Retired => self.commit(bytes),
    }
  }

  fn resume(&mut self, previous: Receipt, bytes: &[u8]) -> io::Result<()> {
    let candidate = self.encode(previous.revision, bytes)?;
    let Ok(digest) = sha256::of(&candidate);

    match previous.digest.cmp(&digest) {
      Ordering::Equal => self.confirm().map(|_| ()),
      Ordering::Less | Ordering::Greater => self.commit(bytes),
    }
  }

  fn commit(&mut self, bytes: &[u8]) -> io::Result<()> {
    let receipt = self.stage(bytes)?;
    sync_parent(&self.claim.path)?;
    self.state = State::Current(Some(receipt));
    Ok(())
  }

  fn stage(&mut self, bytes: &[u8]) -> io::Result<Receipt> {
    let expected = self.confirm()?;
    let revision = expected
      .map_or(0, |previous| previous.revision)
      .checked_add(1)
      .ok_or(ErrorKind::StorageFull)?;
    let mut record = self.encode(revision, bytes)?;
    let Ok(digest) = sha256::of(&record);
    record.extend_from_slice(&digest);
    let stage = self.claim.path.with_extension("pending");
    LocalFiles::run(gone(&stage)).map_err(io::Error::other)?;
    let output = LocalFiles::run(filesystem::create_stage(&stage))?;
    run_shared(filesystem::write_all_at(0, &record), &output)?;
    run_shared(filesystem::sync_file(), &output)?;
    self.claim.check(expected)?;
    LocalFiles::run(filesystem::rename(&stage, &self.claim.path))?;
    let receipt = Receipt { revision, digest };
    self.state = State::Confirming(receipt);
    Ok(receipt)
  }

  fn encode(&self, revision: u64, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let length = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut record = Vec::new();
    record.extend_from_slice(VERSION);
    record.extend_from_slice(&self.claim.account.to_le_bytes());
    record.extend_from_slice(&self.claim.identity);
    record.push(self.claim.number);
    record.extend_from_slice(&self.item.to_le_bytes());
    record.extend_from_slice(&self.writer.to_le_bytes());
    record.extend_from_slice(&revision.to_le_bytes());
    record.extend_from_slice(&length.to_le_bytes());
    record.extend_from_slice(bytes);
    Ok(record)
  }

  pub fn retire(&mut self) -> io::Result<()> {
    match self.state {
      State::Retired => return Ok(()),
      State::Retiring => self.claim.validate()?,

      State::Current(_) | State::Confirming(_) => {
        let _confirmed = self.confirm()?;
        LocalFiles::run(gone(&self.claim.path.with_extension("pending")))
          .map_err(io::Error::other)?;
        LocalFiles::run(gone(&self.claim.path)).map_err(io::Error::other)?;
        self.state = State::Retiring;
      }
    }

    sync_parent(&self.claim.path)?;
    self.state = State::Retired;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{filesystem::TemporaryPath, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  type Failure = Box<dyn std::error::Error>;

  fn root() -> Result<TemporaryPath, Failure> {
    let path = LocalTemporaryDirectories::run(private("draft-slots"))?;
    let Ok(directory) = TemporaryPath::directory(path, |at, fault| {
      console_core_logging::warn!("cleaning {} failed: {fault}", at.display())
    });
    Ok(directory)
  }

  fn first(drafts: &Drafts) -> io::Result<Recovered> {
    let found = drafts.discover()?;
    found.into_iter().next().ok_or(ErrorKind::NotFound)?
  }

  #[test]
  fn items_survive_crashes_and_are_independent_until_retired() -> Result<(), Failure> {
    let root = root()?;
    let drafts = Drafts::under(&root, "notes")?;
    let empty = drafts.discover()?;
    assert!(empty.is_empty());
    let mut first_note = drafts.reserve()?;
    let mut second_note = drafts.reserve()?;
    let Ok(id) = first_note.id();
    let Ok(second_id) = second_note.id();
    assert_ne!(id, second_id);
    first_note.publish(b"first")?;
    second_note.publish(b"second")?;
    let locked = drafts.discover()?;
    assert!(locked.is_empty());
    let pending = first_note.claim.path.with_extension("pending");
    LocalFiles::run(whole(&pending, b"partial"))?;
    let writer = first_note.writer;
    drop(first_note);
    let mut one = first(&drafts)?;
    assert_eq!(one.bytes, b"first");
    assert_eq!(one.slot.id(), Ok(id));
    assert_ne!(one.slot.writer, writer);
    let receipt = one.slot.stage(b"completed")?;
    assert!(matches!(one.slot.state, State::Confirming(value) if value == receipt));
    one.slot.publish(b"completed")?;
    assert!(matches!(one.slot.state, State::Current(Some(value)) if value == receipt));
    drop(one);
    let mut again = first(&drafts)?;
    assert_eq!(again.bytes, b"completed");
    assert_eq!(again.slot.id(), Ok(id));
    again.slot.retire()?;
    again.slot.retire()?;
    assert!(
      matches!(again.slot.publish(b"late update"), Err(fault) if fault.kind() == ErrorKind::PermissionDenied)
    );
    drop(second_note);
    let other = first(&drafts)?;
    assert_eq!(other.bytes, b"second");
    Ok(())
  }

  #[test]
  fn refusal_preserves_the_prior_copy_and_caps_outstanding_claims() -> Result<(), Failure> {
    let root = root()?;
    let drafts = Drafts::under(&root, "notes")?;
    assert!(
      matches!(Drafts::under(&root, "../books"), Err(fault) if fault.kind() == ErrorKind::InvalidInput)
    );
    let mut slot = drafts.reserve()?;
    slot.publish(b"kept")?;
    let oversized = vec![0; 1_048_577];
    assert!(
      matches!(slot.publish(&oversized), Err(fault) if fault.kind() == ErrorKind::FileTooLarge)
    );
    let full = (1..SLOTS)
      .map(|_| drafts.reserve())
      .collect::<io::Result<Vec<_>>>()?;
    assert!(matches!(drafts.reserve(), Err(fault) if fault.kind() == ErrorKind::StorageFull));
    drop(slot);
    let prior = first(&drafts)?;
    assert_eq!(prior.bytes, b"kept");
    drop(prior);
    drop(full);
    Ok(())
  }

  #[test]
  fn replacing_a_writer_fences_stale_publication_and_retirement() -> Result<(), Failure> {
    let root = root()?;
    let drafts = Drafts::under(&root, "notes")?;
    let mut old = drafts.reserve()?;
    old.publish(b"old")?;
    LocalFiles::run(filesystem::remove_file(
      old.claim.path.with_extension("lock"),
    ))?;
    let mut next = first(&drafts)?;
    next.slot.publish(b"new")?;
    assert!(
      matches!(old.publish(b"stale"), Err(fault) if fault.kind() == ErrorKind::PermissionDenied)
    );
    assert!(matches!(old.retire(), Err(fault) if fault.kind() == ErrorKind::PermissionDenied));
    drop(next);
    let latest = first(&drafts)?;
    assert_eq!(latest.bytes, b"new");
    Ok(())
  }

  #[test]
  fn wrong_owner_and_corruption_are_reported_without_hiding_other_items() -> Result<(), Failure> {
    let root = root()?;
    let drafts = Drafts::under(&root, "notes")?;
    let mut foreign = drafts.reserve()?;
    foreign.publish(b"foreign")?;
    let mut broken = drafts.reserve()?;
    broken.publish(b"corrupt")?;
    let mut valid = drafts.reserve()?;
    valid.publish(b"valid")?;
    let destination = foreign.claim.path.clone();
    let source = broken.claim.path.clone();
    let mut payload = LocalFiles::run(read_bounded_bytes(&destination, MAX_RECORD))?;
    let field = payload.get_mut(8).ok_or("missing account")?;
    *field ^= 1;
    let (body, digest) = payload
      .split_last_chunk_mut::<32>()
      .ok_or("missing checksum")?;
    let Ok(recomputed) = sha256::of(body);
    *digest = recomputed;
    LocalFiles::run(whole(&destination, &payload))?;
    LocalFiles::run(whole(&source, b"damaged"))?;
    drop((foreign, broken, valid));
    let found = drafts.discover()?;
    let mut results = found.into_iter();
    let entry = results.next().ok_or("missing valid item")?;
    let recovered = entry?;
    assert_eq!(recovered.bytes, b"valid");
    assert!(
      matches!(results.next(), Some(Err(fault)) if fault.kind() == ErrorKind::PermissionDenied)
    );
    assert!(matches!(results.next(), Some(Err(fault)) if fault.kind() == ErrorKind::InvalidData));
    let damaged = LocalFiles::run(read_bounded_bytes(&source, MAX_RECORD))?;
    let foreign_bytes = LocalFiles::run(read_bounded_bytes(&destination, MAX_RECORD))?;
    assert_eq!(damaged, b"damaged");
    assert_eq!(foreign_bytes, payload);
    Ok(())
  }
}
