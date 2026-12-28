#![cfg(feature = "virtio-block-recovery")]

#[path = "../src/virtio_block/recovery/queue.rs"]
mod queue;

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
  Queue::{Available, Outstanding},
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
  let read = queue.transfer(Read(7), [0; 512], 2);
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
      queue.transfer(request, [0; 512], 1).run(&mut disk),
      Ok([42; 512])
    );
  }

  assert_eq!(queue, Available(2));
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
      queue.transfer(Read(9), [0; 512], 1).run(&mut disk),
      Err(expected)
    );
    assert_eq!(queue, Outstanding);
    assert!(!disk.calls.contains(&ReadPayload));
    disk.calls.clear();
    assert_eq!(
      queue.transfer(Flush, [0; 512], 1).run(&mut disk),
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
      queue.transfer(Read(7), [0; 512], 1).run(&mut disk),
      Err(BlockError::Device)
    );
    assert_eq!(queue, Available(1));
    assert_eq!(disk.calls, [Submit((0, 1)), Poll, Check]);
    disk.reply = GOOD;
    assert_eq!(
      queue.transfer(Read(7), [0; 512], 1).run(&mut disk),
      Ok([42; 512])
    );
  }
}
