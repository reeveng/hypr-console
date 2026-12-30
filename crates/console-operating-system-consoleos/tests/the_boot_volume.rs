//! The boot grant has one selector outside the journal. A crash retains
//! exactly the writes acknowledged by the simulated storage controller.

use console_core_checksums::sha256;
use console_core_computer_concepts::Equality;
use console_core_effect::{
  filesystem::{Access, File, FileOpening, ItemLookup, ItemRemoving, PlatformError},
  portable::Effect,
};
use console_core_number_conversion::checked_index;
use console_core_state_machine::{
  Never,
  identity::{Grant, User},
};
use console_operating_system_consoleos::{
  files::{
    directory::{self, Directory, Update},
    versioned::{Error, Permit, Volume, import, staged::Batch},
  },
  filesystem::{
    boot::{self, Failure},
    folders,
  },
  login::seat,
};
use console_program_contract::services::storage::{
  Block, BlockDevice, BlockReading, BlockSynchronization, BlockWriting,
};
use core::num::NonZeroU64;

const PREFIX: NonZeroU64 = NonZeroU64::MIN;
const EMPTY: [u8; 512] = [0; 512];

struct Media {
  current: Vec<[u8; 512]>,
  durable: Vec<[u8; 512]>,
  flushes: u16,
  writes: u16,
  lose_reply: Option<u16>,
}

impl Media {
  fn blank() -> Result<Self, Never> {
    Ok(Self {
      current: vec![EMPTY; 257],
      durable: vec![EMPTY; 257],
      flushes: 0,
      writes: 0,
      lose_reply: None,
    })
  }

  fn mount(&mut self, source: &Directory) -> Result<Volume<Device<'_>>, Failure> {
    self.current.clone_from(&self.durable);
    boot::mount(seat::User::First, PREFIX, source, Device(self)).run(&mut ())
  }
}

struct Device<'a>(&'a mut Media);

impl BlockReading for Device<'_> {
  type Error = Error;

  fn read_blocks(&mut self, Block(number): Block, into: &mut [u8]) -> Result<(), Error> {
    let position = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let block = self.0.current.get(position).ok_or(Error::OutOfRange)?;
    let target: &mut [u8; 512] = into.try_into().map_err(|_| Error::OutOfRange)?;
    *target = *block;
    Ok(())
  }
}

impl BlockWriting for Device<'_> {
  type Error = Error;

  fn write_blocks(&mut self, Block(number): Block, bytes: &[u8]) -> Result<(), Error> {
    let position = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let block = self.0.current.get_mut(position).ok_or(Error::OutOfRange)?;
    let writes = self.0.writes.checked_add(1).ok_or(Error::Full)?;
    let data = bytes.try_into().map_err(|_| Error::OutOfRange)?;
    self.0.writes = writes;
    *block = data;
    Ok(())
  }
}

impl BlockSynchronization for Device<'_> {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    self.0.durable.clone_from(&self.0.current);
    let flushes = self.0.flushes.checked_add(1).ok_or(Error::Full)?;
    self.0.flushes = flushes;

    match Equality::from(self.0.lose_reply == Some(self.0.flushes)) {
      Equality::Equal => Err(Error::Uncertain),
      Equality::Unequal => Ok(()),
    }
  }
}

fn legacy() -> Result<Directory, Failure> {
  let Ok(mut directory) = Directory::empty();
  directory
    .add_child(directory::Folder::Home, "letter", b"mine")
    .map_err(Error::from)?;
  directory
    .add_child(directory::Folder::Work, "report", b"report")
    .map_err(Error::from)?;
  Ok(directory)
}

fn child<D: BlockDevice>(
  volume: &mut Volume<D>,
  parent: File,
  name: &str,
) -> Result<File, Error> {
  let grant = Grant(1);
  let permits = [Permit {
    file: parent,
    grant,
    access: Access::Read,
  }];
  let mut files = volume.client(User(1), &permits)?;
  let folder = files.open(grant, parent, Access::Read)?;
  let item = files.lookup(folder, name)?;
  Ok(item.file)
}

fn move_letter(volume: &mut Volume<Batch>) -> Result<(), Error> {
  let mut view = folders::local(volume, User(1)).map_err(|_| Error::Corrupt)?;
  directory::stage(Update::Move("home/letter", "work/moved"))
    .run(&mut view)
    .map_err(|_| Error::Corrupt)
}

#[test]
fn publication_exposes_only_the_verified_commit_and_preserves_identity() -> Result<(), Failure> {
  let source = legacy()?;

  for durable in 0..=3 {
    let Ok(mut media) = Media::blank();
    let mut volume = media.mount(&source)?;
    let root = volume.root()?;
    let home = child(&mut volume, root, "home")?;
    let work = child(&mut volume, root, "work")?;
    let file = child(&mut volume, home, "letter")?;
    let (mut device, mut writer) = volume.into_staged()?;
    writer.access(move_letter)?;

    for _ in 0..durable {
      assert_eq!(writer.access(move_letter), Err(Error::Unavailable));
      assert_eq!(writer.confirmed(Block(255)), Err(Error::Stale));
      let pending = writer.pending()?;
      let next = pending.ok_or(Error::Corrupt)?;
      device.write_blocks(next.block, &next.data)?;
      device.flush()?;
      writer.confirmed(next.block)?;
    }

    let pending = writer.pending()?;

    match durable {
      3 => {
        assert!(pending.is_none());
        let current = writer.access(|staged: &mut Volume<Batch>| child(staged, work, "moved"))?;
        assert_eq!(current, file);
      }
      _ => {
        assert!(pending.is_some());
        let Ok(()) = writer.seal();
        assert_eq!(writer.access(move_letter), Err(Error::Uncertain));
      }
    }

    let mut replayed = media.mount(&source)?;

    match durable {
      3 => {
        assert_eq!(child(&mut replayed, work, "moved"), Ok(file));
        assert_eq!(child(&mut replayed, home, "letter"), Err(Error::NotFound));
      }
      _ => {
        assert_eq!(child(&mut replayed, home, "letter"), Ok(file));
        assert_eq!(child(&mut replayed, work, "moved"), Err(Error::NotFound));
      }
    }
  }

  Ok(())
}

#[test]
fn each_lost_flush_reply_resumes_to_the_same_durable_volume() -> Result<(), Failure> {
  let source = legacy()?;
  let Ok(mut reference) = Media::blank();
  let mut baseline = reference.mount(&source)?;
  let root = baseline.root()?;
  let home = child(&mut baseline, root, "home")?;
  let letter = child(&mut baseline, home, "letter")?;
  let work = child(&mut baseline, root, "work")?;
  let report = child(&mut baseline, work, "report")?;
  assert_eq!(root.namespace, 0x1_0000_0000_0000_0001_u128);
  drop(baseline);

  for cut in 1..=reference.flushes {
    let Ok(mut media) = Media::blank();
    media.lose_reply = Some(cut);
    assert!(matches!(
      media.mount(&source),
      Err(
        Failure::Volume(Error::Uncertain)
          | Failure::Import(import::Failure::Request(PlatformError::SystemError {
            source: Error::Uncertain,
            ..
          }))
      )
    ));
    let mut resumed = media.mount(&source)?;
    assert_eq!(child(&mut resumed, home, "letter"), Ok(letter));
    assert_eq!(child(&mut resumed, work, "report"), Ok(report));
    drop(resumed);
    assert_eq!(reference.durable, media.durable);
  }

  Ok(())
}

#[test]
fn active_recovery_never_resurrects_a_deleted_legacy_item() -> Result<(), Failure> {
  let Ok(mut media) = Media::blank();
  let source = legacy()?;
  assert_eq!(
    boot::active(seat::User::First, PREFIX).run(&mut Device(&mut media)),
    Ok(None)
  );
  let mut volume = media.mount(&source)?;
  let root = volume.root()?;
  let home = child(&mut volume, root, "home")?;
  let letter = child(&mut volume, home, "letter")?;
  let grant = Grant(2);
  let rights = [Permit {
    grant,
    file: letter,
    access: Access::Transfer,
  }];
  let mut files = volume.client(User(1), &rights)?;
  let document = files.open(grant, letter, Access::Transfer)?;
  files.remove(document)?;
  drop(volume);
  let writes = media.writes;
  assert_eq!(
    boot::active(seat::User::First, PREFIX).run(&mut Device(&mut media)),
    Ok(Some(()))
  );
  let mut reopened = media.mount(&source)?;
  assert_eq!(child(&mut reopened, home, "letter"), Err(Error::NotFound));
  drop(reopened);
  assert_eq!(media.writes, writes);
  Ok(())
}

#[test]
fn selector_loss_damage_and_wrong_seat_or_prefix_refuse_without_writes() -> Result<(), Failure> {
  let Ok(mut media) = Media::blank();
  let source = legacy()?;
  let second =
    boot::mount(seat::User::Second, PREFIX, &source, Device(&mut media)).run(&mut ())?;
  let root = second.root()?;
  assert_eq!(root.namespace, 0x1_0000_0000_0000_0002_u128);
  drop(second);
  let writes = media.writes;
  assert!(matches!(
    media.mount(&source),
    Err(Failure::Volume(Error::WrongNamespace))
  ));
  assert!(matches!(
    boot::mount(
      seat::User::Second,
      NonZeroU64::MAX,
      &source,
      Device(&mut media)
    )
    .run(&mut ()),
    Err(Failure::Volume(Error::WrongNamespace))
  ));
  let selector = media.durable.last_mut().ok_or(Error::OutOfRange)?;
  let checksum = selector.last_mut().ok_or(Error::OutOfRange)?;
  *checksum ^= 1;
  assert!(matches!(
    media.mount(&source),
    Err(Failure::InvalidSelector)
  ));
  let damaged = media.durable.last_mut().ok_or(Error::OutOfRange)?;
  *damaged = EMPTY;
  assert!(matches!(
    media.mount(&source),
    Err(Failure::MissingSelector)
  ));
  assert_eq!(media.writes, writes);
  Ok(())
}

#[test]
fn even_a_nonzero_byte_at_the_end_of_an_unmarked_extent_prevents_initialization()
-> Result<(), Failure> {
  let Ok(mut media) = Media::blank();
  let source = legacy()?;
  let sector = media.durable.get_mut(255).ok_or(Error::OutOfRange)?;
  let end = sector.last_mut().ok_or(Error::OutOfRange)?;
  *end = 1;
  assert!(matches!(
    media.mount(&source),
    Err(Failure::MissingSelector)
  ));
  assert_eq!(media.writes, 0);
  Ok(())
}

#[test]
fn damaged_journals_are_never_reformatted_in_either_phase() -> Result<(), Failure> {
  let source = legacy()?;

  for (cut, active) in [(Some(5), None), (None, Some(()))] {
    let Ok(mut media) = Media::blank();
    media.lose_reply = cut;

    match cut {
      Some(_) => assert!(matches!(
        media.mount(&source),
        Err(
          Failure::Volume(Error::Uncertain)
            | Failure::Import(import::Failure::Request(PlatformError::SystemError {
              source: Error::Uncertain,
              ..
            }))
        )
      )),
      None => {
        let installed = media.mount(&source)?;
        drop(installed);
      }
    }

    assert_eq!(
      boot::active(seat::User::First, PREFIX).run(&mut Device(&mut media)),
      Ok(active)
    );
    let writes = media.writes;
    let header = media.durable.first_mut().ok_or(Error::OutOfRange)?;
    let checksum = header.last_mut().ok_or(Error::OutOfRange)?;
    *checksum ^= 1;
    assert!(matches!(
      media.mount(&source),
      Err(Failure::Volume(Error::Corrupt))
    ));
    assert_eq!(media.writes, writes);
  }

  Ok(())
}

#[test]
fn an_active_selector_cannot_authorize_formatting_an_empty_journal() -> Result<(), Failure> {
  let Ok(mut media) = Media::blank();
  let source = legacy()?;
  let installed = media.mount(&source)?;
  drop(installed);
  let writes = media.writes;
  let (_, journal) = media.durable.split_last_mut().ok_or(Error::OutOfRange)?;
  journal.fill(EMPTY);
  assert!(matches!(
    media.mount(&source),
    Err(Failure::Volume(Error::Unformatted))
  ));
  assert_eq!(media.writes, writes);
  Ok(())
}

#[test]
fn the_two_seats_have_disjoint_sectors_and_reserved_identities() {
  use seat::User::{First, Second};

  assert_eq!(boot::HEADER, 80);
  assert_eq!(boot::owner(First), Ok(User(1)));
  assert_eq!(boot::owner(Second), Ok(User(2)));
  assert_eq!(
    boot::namespace(First, PREFIX),
    Ok(0x1_0000_0000_0000_0001_u128)
  );
  assert_eq!(
    boot::namespace(Second, PREFIX),
    Ok(0x1_0000_0000_0000_0002_u128)
  );
  assert_eq!(boot::sector(First, Block(0)), Ok(88));
  assert_eq!(boot::sector(First, Block(255)), Ok(343));
  assert_eq!(boot::sector(Second, Block(0)), Ok(344));
  assert_eq!(boot::sector(Second, Block(255)), Ok(599));
  assert_eq!(boot::sector(First, Block(boot::BLOCKS)), Ok(81));
  assert_eq!(boot::sector(Second, Block(boot::BLOCKS)), Ok(82));

  for user in [First, Second] {
    assert_eq!(
      boot::sector(user, Block(257)),
      Err(Failure::Volume(Error::OutOfRange))
    );
    assert_eq!(
      boot::sector(user, Block(u64::MAX)),
      Err(Failure::Volume(Error::OutOfRange))
    );
  }
}

fn header(tag: &[u8; 8], prefix: u64, padding: u8) -> Result<[u8; 512], Error> {
  let mut sector = EMPTY;
  let (body, checksum) = sector
    .split_last_chunk_mut::<32>()
    .ok_or(Error::OutOfRange)?;
  let (marker, fields) = body.split_first_chunk_mut::<8>().ok_or(Error::OutOfRange)?;
  *marker = *tag;
  let (number, reserved) = fields
    .split_first_chunk_mut::<8>()
    .ok_or(Error::OutOfRange)?;
  *number = prefix.to_be_bytes();
  let last = reserved.last_mut().ok_or(Error::OutOfRange)?;
  *last = padding;
  let Ok(hash) = sha256::of(body);
  *checksum = hash;
  Ok(sector)
}

#[test]
fn host_prefix_requires_canonical_reserved_bytes_and_a_valid_checksum() -> Result<(), Error> {
  let mut valid = header(b"COSVOL01", 1, 0)?;
  assert_eq!(boot::prefix(&valid), Ok(PREFIX));
  let checksum = valid.last_mut().ok_or(Error::OutOfRange)?;
  *checksum ^= 1;
  let padded = header(b"COSVOL01", 1, 1)?;
  let zero = header(b"COSVOL01", 0, 0)?;
  let foreign = header(b"COSVOL02", 1, 0)?;

  for damaged in [valid, padded, zero, foreign] {
    assert_eq!(boot::prefix(&damaged), Err(Failure::InvalidHeader));
  }

  Ok(())
}
