//! Exercise the guest codec against a device that can lose buffered writes
//! or lose an acknowledgement at any block boundary. The five boundaries
//! are selector read, body write, body flush, selector write and final flush.

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_consoleos::publication;

use console_core_computer_concepts::Equality;
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_operating_system_consoleos::interprocess_communication::document_store::{
  Commit, Document, OperationIdentifier, publish, reopen,
};
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};
use publication::{Damaged, VACANT, Volume};

#[derive(Debug, PartialEq, Eq)]
enum Failure {
  Lost,
  Damage,
  Range,
  AcceptedDamage,
}

impl From<Damaged> for Failure {
  fn from(_: Damaged) -> Self {
    Self::Damage
  }
}

#[derive(Clone, Copy)]
struct Media {
  body: [u8; 512],
  selector: [u8; 512],
}

impl Media {
  const NEW: Self = Self {
    body: [0; 512],
    selector: VACANT,
  };

  fn block(&mut self, start: Block) -> Result<&mut [u8; 512], Failure> {
    match start {
      Block(0) => Ok(&mut self.body),
      Block(1) => Ok(&mut self.selector),
      Block(2..) => Err(Failure::Range),
    }
  }
}

struct Device {
  durable: Media,
  pending: Media,
  lose_reply: Option<u32>,
  calls: u32,
}

impl Device {
  fn boot(durable: Media, lose_reply: Option<u32>) -> Result<Volume<Self>, Never> {
    Ok(Volume(Self {
      durable,
      pending: durable,
      lose_reply,
      calls: 0,
    }))
  }

  fn acknowledge(&mut self) -> Result<(), Failure> {
    self.calls = self.calls.within_limits_add(1);

    match Equality::from(self.lose_reply == Some(self.calls)) {
      Equality::Equal => Err(Failure::Lost),
      Equality::Unequal => Ok(()),
    }
  }
}

impl BlockReading for Device {
  type Error = Failure;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Failure> {
    let destination = <&mut [u8; 512]>::try_from(into).map_err(|_| Failure::Range)?;
    let source = self.pending.block(start)?;
    *destination = *source;
    self.acknowledge()
  }
}

impl BlockWriting for Device {
  type Error = Failure;

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Failure> {
    let block = <[u8; 512]>::try_from(bytes).map_err(|_| Failure::Range)?;
    let destination = self.pending.block(start)?;
    *destination = block;
    self.acknowledge()
  }
}

impl BlockSynchronization for Device {
  type Error = Failure;

  fn flush(&mut self) -> Result<(), Failure> {
    self.durable = self.pending;
    self.acknowledge()
  }
}

fn request() -> Result<Document, Failure> {
  let Ok(operation) = OperationIdentifier::from_wire(9001);
  let valid = operation.ok_or(Failure::Range)?;

  Ok(Document {
    operation: valid,
    bytes: *b"Console\n",
  })
}

#[test]
fn crash_at_each_io_boundary_then_retry_from_disk() -> Result<(), Failure> {
  let document = request()?;

  for boundary in 1..=5 {
    let Ok(mut guest) = Device::boot(Media::NEW, Some(boundary));
    assert_eq!(publish(document).run(&mut guest), Err(Failure::Lost));
    let Ok(mut restarted) = Device::boot(guest.0.durable, None);
    let observed = reopen().run(&mut restarted)?;
    let (visible, retry) = match boundary {
      5 => (Some(document), Commit::Recovered),
      _ => (None, Commit::Published),
    };
    assert_eq!(observed.published(), Ok(visible));
    assert_eq!(publish(document).run(&mut restarted), Ok(retry));
    let Ok(mut next) = Device::boot(restarted.0.durable, None);
    assert_eq!(publish(document).run(&mut next), Ok(Commit::Recovered));
  }

  Ok(())
}

#[test]
fn another_crash_during_recovery_preserves_the_publication_point() -> Result<(), Failure> {
  fn check_recovery_crashes(
    document: Document,
    first: u32,
    durable: Media,
  ) -> Result<(), Failure> {
    let recovery_steps = match first {
      5 => 3,
      _ => 5,
    };

    for second in 1..=recovery_steps {
      let Ok(mut retry) = Device::boot(durable, Some(second));
      assert_eq!(publish(document).run(&mut retry), Err(Failure::Lost));
      let Ok(expected) = expected_commit((first, second));
      verify_publication(document, retry.0.durable, expected)?;
    }

    Ok(())
  }

  fn expected_commit((first, second): (u32, u32)) -> Result<Commit, Never> {
    Ok(match (first, second) {
      (5, _) | (_, 5) => Commit::Recovered,
      _ => Commit::Published,
    })
  }

  fn verify_publication(
    document: Document,
    durable: Media,
    expected: Commit,
  ) -> Result<(), Failure> {
    let Ok(mut restarted) = Device::boot(durable, None);
    assert_eq!(publish(document).run(&mut restarted), Ok(expected));
    let Ok(mut reader) = Device::boot(restarted.0.durable, None);
    let observed = reopen().run(&mut reader)?;
    assert_eq!(observed.published(), Ok(Some(document)));

    Ok(())
  }

  let document = request()?;

  for first in 1..=5 {
    let Ok(mut writer) = Device::boot(Media::NEW, Some(first));
    assert_eq!(publish(document).run(&mut writer), Err(Failure::Lost));

    check_recovery_crashes(document, first, writer.0.durable)?;
  }

  Ok(())
}

#[test]
fn visible_but_unflushed_selector_requires_a_barrier_on_retry() -> Result<(), Failure> {
  let document = request()?;
  let Ok(mut disk) = Device::boot(Media::NEW, Some(4));
  assert_eq!(publish(document).run(&mut disk), Err(Failure::Lost));
  disk.0.lose_reply = Some(7);
  assert_eq!(publish(document).run(&mut disk), Err(Failure::Lost));
  assert_eq!(publish(document).run(&mut disk), Ok(Commit::Recovered));
  let Ok(mut reboot) = Device::boot(disk.0.durable, None);
  assert_eq!(publish(document).run(&mut reboot), Ok(Commit::Recovered));

  Ok(())
}

#[test]
fn torn_or_erased_committed_blocks_never_authorize_an_overwrite() -> Result<(), Failure> {
  let document = request()?;
  let Ok(mut disk) = Device::boot(Media::NEW, None);
  assert_eq!(publish(document).run(&mut disk), Ok(Commit::Published));

  for block in [Block(0), Block(1)] {
    check_bytes(disk.0.durable, block, document)?;
    let mut erased = disk.0.durable;
    let sector = erased.block(block)?;
    sector.fill(0);
    let Ok(mut reboot) = Device::boot(erased, None);
    assert_eq!(publish(document).run(&mut reboot), Err(Failure::Damage));
  }

  Ok(())
}

fn check_bytes(media: Media, block: Block, document: Document) -> Result<(), Failure> {
  for offset in 0..512 {
    let mut damaged = media;
    let sector = damaged.block(block)?;
    let byte = sector.get_mut(offset).ok_or(Failure::Range)?;
    *byte ^= 1;
    let Ok(mut reboot) = Device::boot(damaged, None);
    let result = publish(document).run(&mut reboot);

    match (result, reboot.0.calls) {
      (Err(Failure::Damage), 2) => {}
      (Ok(_) | Err(_), _) => return Err(Failure::AcceptedDamage),
    }
  }

  Ok(())
}

#[test]
fn a_reader_can_recover_a_revision_without_block_write_access() -> Result<(), Failure> {
  struct Reader(Device);

  impl BlockReading for Reader {
    type Error = Failure;

    fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Failure> {
      self.0.read_blocks(start, into)
    }
  }

  impl BlockSynchronization for Reader {
    type Error = Failure;

    fn flush(&mut self) -> Result<(), Failure> {
      self.0.flush()
    }
  }

  let document = request()?;
  let Ok(mut writer) = Device::boot(Media::NEW, None);
  assert_eq!(publish(document).run(&mut writer), Ok(Commit::Published));
  let mut reader = Volume(Reader(writer.0));
  let record = reopen().run(&mut reader)?;
  assert_eq!(record.published(), Ok(Some(document)));
  Ok(())
}

#[test]
fn the_retained_receipt_must_match_the_volume_on_replay() -> Result<(), Failure> {
  let document = request()?;
  let Ok(mut writer) = Device::boot(Media::NEW, None);
  let (outcome, confirmed) = publication::submit(document, [0; 16]).run(&mut writer)?;
  assert_eq!(outcome, Commit::Published);
  assert_eq!(
    publication::submit(document, confirmed).run(&mut writer),
    Ok((Commit::Recovered, confirmed))
  );
  let mut changed = document;
  changed.bytes = *b"changed!";
  assert_eq!(
    publication::submit(changed, confirmed).run(&mut writer),
    Ok((Commit::Conflict, confirmed))
  );
  let Ok(mut empty) = Device::boot(Media::NEW, None);
  assert_eq!(
    publication::submit(document, confirmed).run(&mut empty),
    Err(Failure::Damage)
  );
  assert_eq!(empty.0.pending.selector, VACANT);
  assert_eq!(empty.0.pending.body, [0; 512]);
  Ok(())
}

#[test]
fn a_lost_acknowledgement_reconciles_the_retained_record_from_disk() -> Result<(), Failure> {
  let document = request()?;
  let Ok(mut writer) = Device::boot(Media::NEW, Some(5));
  assert_eq!(
    publication::submit(document, [0; 16]).run(&mut writer),
    Err(Failure::Lost)
  );
  let Ok(mut restarted) = Device::boot(writer.0.durable, None);
  let (outcome, recovered) = publication::submit(document, [0; 16]).run(&mut restarted)?;
  assert_eq!(outcome, Commit::Recovered);
  assert_eq!(publication::verify(&recovered).run(&mut restarted), Ok(()));
  Ok(())
}
