#![cfg(feature = "virtio-block-recovery")]

#[path = "../src/virtio_block/recovery/queue.rs"]
mod queue;

#[cfg(feature = "installed-generation")]
use console_core_iteration::reject::*;
use console_core_state_machine::{Never, portable::Effect};
use console_kernel::paravirtual_devices::block::{
  BlockError,
  split_queue::{
    SectorData,
    Transfer::{self, Flush, Read, Write},
  },
};
use queue::{
  Completion, Port,
  Queue::{Available, Retired},
};

#[derive(Debug, PartialEq, Eq)]
enum Call {
  Submit((u16, u16)),
  Poll,
  Check,
  ReadPayload,
}

use Call::{Check, Poll, ReadPayload, Submit};

struct Disk {
  calls: Vec<Call>,
  indices: std::vec::IntoIter<u16>,
  reply: Completion,
}

impl Port for Disk {
  fn submit(&mut self, indices: (u16, u16), _: Transfer, _: SectorData) -> Result<u16, Never> {
    self.calls.push(Submit(indices));
    Ok(9)
  }

  fn produced(&mut self) -> Result<u16, Never> {
    self.calls.push(Poll);
    Ok(match self.indices.next() {
      Some(produced) => produced,
      None => u16::MAX,
    })
  }

  fn completion(&mut self) -> Result<Completion, Never> {
    self.calls.push(Check);
    Ok(self.reply)
  }

  fn payload(&mut self) -> Result<SectorData, Never> {
    self.calls.push(ReadPayload);
    Ok([42; 512])
  }
}

const GOOD: Completion = Completion {
  id: 9,
  status: 0,
  written: 513,
};

#[test]
fn the_producer_index_can_wrap_while_polling() {
  let mut disk = Disk {
    calls: Vec::new(),
    indices: vec![u16::MAX, 0, 1, 2].into_iter(),
    reply: GOOD,
  };
  let mut queue = Available(u16::MAX);
  let read = queue::transfer(&mut queue, Read(7), [0; 512], 2);
  assert!(disk.calls.is_empty());
  assert_eq!(read.run(&mut disk), Ok([42; 512]));
  assert_eq!(
    disk.calls,
    [Submit((u16::MAX, 0)), Poll, Poll, Check, ReadPayload]
  );
  assert_eq!(queue, Available(0));
  disk.reply.written = 1;

  for request in [Write(8), Flush] {
    assert_eq!(
      queue::transfer(&mut queue, request, [0; 512], 1).run(&mut disk),
      Ok([42; 512])
    );
  }

  assert_eq!(queue, Available(2));
}

#[test]
fn a_zero_poll_budget_retires_the_submitted_chain_without_reading_the_device() {
  let mut disk = Disk {
    calls: Vec::new(),
    indices: vec![1].into_iter(),
    reply: GOOD,
  };
  let mut queue = Available(0);
  assert_eq!(
    queue::transfer(&mut queue, Read(7), [0; 512], 0).run(&mut disk),
    Err(BlockError::Timeout)
  );
  assert_eq!(queue, Retired);
  assert_eq!(disk.calls, [Submit((0, 1))]);
}

#[test]
fn ambiguous_results_forbid_all_later_dma_access() {
  for (produced, reply, expected) in [
    (0, GOOD, BlockError::Timeout),
    (2, GOOD, BlockError::Completion),
    (1, Completion { id: 8, ..GOOD }, BlockError::Completion),
    (
      1,
      Completion {
        written: 512,
        ..GOOD
      },
      BlockError::Completion,
    ),
    (1, Completion { status: 1, ..GOOD }, BlockError::Device),
    (
      1,
      Completion {
        status: 3,
        written: 1,
        ..GOOD
      },
      BlockError::Device,
    ),
  ] {
    let mut disk = Disk {
      calls: Vec::new(),
      indices: vec![produced, 1].into_iter(),
      reply,
    };
    let mut queue = Available(0);
    assert_eq!(
      queue::transfer(&mut queue, Read(9), [0; 512], 1).run(&mut disk),
      Err(expected)
    );
    assert_eq!(queue, Retired);
    assert!(!disk.calls.contains(&ReadPayload));
    disk.calls.clear();
    assert_eq!(
      queue::transfer(&mut queue, Flush, [0; 512], 1).run(&mut disk),
      Err(BlockError::Completion)
    );
    assert!(disk.calls.is_empty());
  }
}

#[test]
fn a_status_only_rejection_releases_the_chain_without_returning_data() {
  for status in [1, 2] {
    let mut disk = Disk {
      calls: Vec::new(),
      indices: vec![1, 2].into_iter(),
      reply: Completion {
        status,
        written: 1,
        ..GOOD
      },
    };
    let mut queue = Available(0);
    assert_eq!(
      queue::transfer(&mut queue, Read(7), [0; 512], 1).run(&mut disk),
      Err(BlockError::Device)
    );
    assert_eq!(queue, Available(1));
    assert_eq!(disk.calls, [Submit((0, 1)), Poll, Check]);
    disk.reply = GOOD;
    assert_eq!(
      queue::transfer(&mut queue, Read(7), [0; 512], 1).run(&mut disk),
      Ok([42; 512])
    );
  }
}

#[cfg(feature = "installed-generation")]
#[path = "../src/virtio_block/recovery/publication.rs"]
mod publication;

#[cfg(feature = "installed-generation")]
#[test]
fn readback_cannot_publish_another_sector_or_advance_an_earlier_phase() {
  use console_core_state_machine::SingleEffectMachine;
  use publication::{Outcome, Publication, Request, Work};
  let mut machine = Publication::New;
  let completed = |operation| Request::Completed { operation };
  assert_eq!(
    machine.observe(Request::Start(12)),
    Ok(Some(Work::Issue(Write(12))))
  );
  assert_eq!(machine.observe(completed(Write(24))), Ok(None));
  assert_eq!(machine.observe(completed(Read(12))), Ok(None));
  assert_eq!(machine, Publication::Writing(12));
  assert_eq!(
    machine.observe(completed(Write(12))),
    Ok(Some(Work::Issue(Flush)))
  );
  assert_eq!(machine.observe(completed(Write(12))), Ok(None));
  assert_eq!(
    machine.observe(completed(Flush)),
    Ok(Some(Work::Issue(Read(12))))
  );
  assert_eq!(machine.observe(completed(Read(24))), Ok(None));
  assert_eq!(machine, Publication::Verifying(12));
  assert_eq!(
    machine.observe(completed(Read(12))),
    Ok(Some(Work::Finish(Ok(Outcome::Published))))
  );
  assert_eq!(machine.observe(completed(Read(12))), Ok(None));
  assert_eq!(machine, Publication::Finished);
}

#[cfg(feature = "installed-generation")]
#[test]
fn one_poll_per_turn_and_no_receipt_before_verified_readback() -> Result<(), BlockError> {
  for (expected, result) in [
    (42, Ok(Some(publication::Outcome::Published))),
    (41, Err(BlockError::Completion)),
  ] {
    let mut disk = Disk {
      calls: Vec::new(),
      indices: vec![0, 0, 1, 1, 2, 2, 3].into_iter(),
      reply: Completion { written: 1, ..GOOD },
    };
    let mut queue = Available(0);
    let bytes = [expected; 512];
    let mut pending = publication::Pending::begin(&mut queue, &mut disk, 12, bytes, 7)?;
    assert_eq!(disk.calls, [Submit((0, 1))]);
    assert_eq!(
      pending
        .advance(&mut queue, &bytes, &[0; 512])
        .run(&mut disk),
      Ok(None)
    );
    assert_eq!(disk.calls, [Submit((0, 1)), Poll]);
    assert_eq!(
      queue::transfer(&mut queue, Read(1), bytes, 10).run(&mut disk),
      Err(BlockError::Completion)
    );

    for _ in 0..5 {
      assert_eq!(
        pending
          .advance(&mut queue, &bytes, &[0; 512])
          .run(&mut disk),
        Ok(None)
      );
    }

    disk.reply = GOOD;
    assert_eq!(
      pending
        .advance(&mut queue, &bytes, &[0; 512])
        .run(&mut disk),
      result
    );
    assert_eq!(queue, Available(3));
    assert_eq!(disk.calls.iter().reject(|call| **call != Poll).count(), 7);
  }

  Ok(())
}

#[cfg(feature = "installed-generation")]
#[test]
fn a_stalled_flush_retires_dma_without_waiting_in_any_turn() -> Result<(), BlockError> {
  let mut disk = Disk {
    calls: Vec::new(),
    indices: vec![1, 1, 2].into_iter(),
    reply: Completion { written: 1, ..GOOD },
  };
  let mut queue = Available(0);
  let bytes = [42; 512];
  let mut pending = publication::Pending::begin(&mut queue, &mut disk, 24, bytes, 2)?;

  for _ in 0..2 {
    assert_eq!(
      pending
        .advance(&mut queue, &bytes, &[0; 512])
        .run(&mut disk),
      Ok(None)
    );
  }

  assert_eq!(
    pending
      .advance(&mut queue, &bytes, &[0; 512])
      .run(&mut disk),
    Err(BlockError::Timeout)
  );
  assert_eq!(queue, Retired);
  assert_eq!(disk.indices.next(), Some(2));
  Ok(())
}

#[cfg(feature = "installed-generation")]
#[test]
fn refused_write_preserves_the_old_record_only_after_matching_readback() -> Result<(), BlockError>
{
  for (old, expected) in [
    (42, Ok(Some(publication::Outcome::Preserved))),
    (17, Err(BlockError::Completion)),
  ] {
    let mut disk = Disk {
      calls: Vec::new(),
      indices: vec![1, 2].into_iter(),
      reply: Completion {
        status: 1,
        written: 1,
        ..GOOD
      },
    };
    let mut queue = Available(0);
    let bytes = [99; 512];
    let mut pending = publication::Pending::begin(&mut queue, &mut disk, 24, bytes, 2)?;
    assert_eq!(
      pending
        .advance(&mut queue, &bytes, &[old; 512])
        .run(&mut disk),
      Ok(None)
    );
    assert_eq!(disk.calls, [Submit((0, 1)), Poll, Check, Submit((1, 2))]);
    disk.reply = GOOD;
    assert_eq!(
      pending
        .advance(&mut queue, &bytes, &[old; 512])
        .run(&mut disk),
      expected
    );
    assert_eq!(queue, Available(2));
  }

  Ok(())
}
