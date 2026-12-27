//! Split-ring format and completion validation for the transitional block queue.
//! The batch's accepted completions determine the next used entry.
//!
//! Adapted from rcore-os/virtio-drivers at bd4e84647b620c12322363b8d85f3a6adb79bb02.
//! Copyright (c) 2019-2020 rCore Developers. See LICENSE-MIT.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_concurrency::pair::{Completions, DuplicateCompletion};
use console_core_state_machine::Never;

use super::{BlockError, Slot};

pub const QUEUE_SIZE: u32 = 8;
pub const PAGE_BYTES: u64 = 4096;
pub const AVAILABLE: u64 = 128;
pub const AVAILABLE_INDEX: u64 = AVAILABLE + 2;
pub const AVAILABLE_READS: u16 = 2;
pub const USED_INDEX: u64 = PAGE_BYTES + 2;
pub const DMA_BYTES: u64 = PAGE_BYTES * 3;

const FIRST_AVAILABLE: u64 = AVAILABLE + 4;
const SECOND_AVAILABLE: u64 = AVAILABLE + 6;
const FIRST_USED_ENTRY: u64 = PAGE_BYTES + 4;
const SECOND_USED_ENTRY: u64 = FIRST_USED_ENTRY + 8;
const FIRST_BUFFER: u64 = PAGE_BYTES * 2;
const SLOT_BYTES: u64 = 1024;
const SECOND_BUFFER: u64 = FIRST_BUFFER + SLOT_BYTES;
const PAYLOAD: u64 = 16;
const RESPONSE: u64 = 528;
const DESCRIPTOR_BYTES: u64 = 16;
const WRITTEN: u32 = 513;
const NEXT: u16 = 1;
const DEVICE_WRITE: u16 = 2;
const FIRST_HEAD: u16 = 0;
const SECOND_HEAD: u16 = 3;

pub type SectorData = [u8; 512];

pub struct DmaBase(pub u64);

pub struct DescriptorHead(pub u32);

#[derive(Clone, Copy)]
pub enum Transfer {
  Read(u64),
  Write(u64),
  Flush,
}

impl Transfer {
  pub fn check_completion(self, written: u32, status: u8) -> Result<(), BlockError> {
    let expected = match self {
      Self::Read(_) => WRITTEN,
      Self::Write(_) | Self::Flush => 1,
    };

    match (status, written == expected) {
      (0, true) => Ok(()),
      (0, false) => Err(BlockError::Completion),
      (_, _) => Err(BlockError::Device),
    }
  }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ReadHeader {
  operation: u32,
  reserved: u32,
  sector: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Descriptor {
  address: u64,
  length: u32,
  flags: u16,
  next: u16,
}

const _: () = {
  assert!(core::mem::size_of::<ReadHeader>() == 16);
  assert!(core::mem::size_of::<Descriptor>() == 16);
  assert!(core::mem::offset_of!(Descriptor, flags) == 12);
  assert!(core::mem::offset_of!(ReadHeader, sector) == 8);
  assert!(SECOND_BUFFER + SLOT_BYTES <= DMA_BYTES);
};

pub struct SlotLayout {
  head: u16,
  pub header: u64,
  pub payload: u64,
  pub response: u64,
  pub available: u64,
}

impl SlotLayout {
  pub fn for_slot(slot: Slot) -> Result<Self, Never> {
    let (head, header, available) = match slot {
      Slot::First => (FIRST_HEAD, FIRST_BUFFER, FIRST_AVAILABLE),
      Slot::Second => (SECOND_HEAD, SECOND_BUFFER, SECOND_AVAILABLE),
    };

    Ok(Self {
      head,
      header,
      payload: header.within_limits_add(PAYLOAD),
      response: header.within_limits_add(RESPONSE),
      available,
    })
  }

  pub fn chain(&self, DmaBase(base): DmaBase, sector: u64) -> Result<ReadChain, Never> {
    self.transfer(DmaBase(base), Transfer::Read(sector))
  }

  pub fn transfer(&self, DmaBase(base): DmaBase, request: Transfer) -> Result<ReadChain, Never> {
    let data_index = self.head.within_limits_add(1);
    let response_index = self.head.within_limits_add(2);
    let (operation, sector, header_next, data_flags) = match request {
      Transfer::Read(sector) => (0, sector, data_index, NEXT | DEVICE_WRITE),
      Transfer::Write(sector) => (1, sector, data_index, NEXT),
      Transfer::Flush => (4, 0, response_index, 0),
    };
    let header = ReadHeader {
      operation,
      reserved: 0,
      sector,
    };
    let descriptors = [
      (
        u64::from(self.head).within_limits_multiply(DESCRIPTOR_BYTES),
        Descriptor {
          address: base.within_limits_add(self.header),
          length: 16,
          flags: NEXT,
          next: header_next,
        },
      ),
      (
        u64::from(data_index).within_limits_multiply(DESCRIPTOR_BYTES),
        Descriptor {
          address: base.within_limits_add(self.payload),
          length: 512,
          flags: data_flags,
          next: response_index,
        },
      ),
      (
        u64::from(response_index).within_limits_multiply(DESCRIPTOR_BYTES),
        Descriptor {
          address: base.within_limits_add(self.response),
          length: 1,
          flags: DEVICE_WRITE,
          next: 0,
        },
      ),
    ];

    Ok(ReadChain {
      head: self.head,
      header,
      descriptors,
    })
  }
}

pub struct ReadChain {
  pub head: u16,
  pub header: ReadHeader,
  pub descriptors: [(u64, Descriptor); 3],
}

pub struct UsedReads(Completions);

impl From<Completions> for UsedReads {
  fn from(completed: Completions) -> Self {
    Self(completed)
  }
}

impl UsedReads {
  pub fn next_entry(&self, produced: u16) -> Result<Option<u64>, BlockError> {
    match (self.0, produced) {
      (Completions::Waiting, 0)
      | (Completions::First | Completions::Second, 1)
      | (Completions::Both, 2) => Ok(None),
      (Completions::Waiting, 1 | 2) => Ok(Some(FIRST_USED_ENTRY)),
      (Completions::First | Completions::Second, 2) => Ok(Some(SECOND_USED_ENTRY)),
      _ => Err(BlockError::Completion),
    }
  }

  pub fn slot(
    &self,
    DescriptorHead(head): DescriptorHead,
    written: u32,
  ) -> Result<Slot, BlockError> {
    let slot = match (u16::try_from(head), written) {
      (Ok(FIRST_HEAD), 1..=WRITTEN) => Slot::First,
      (Ok(SECOND_HEAD), 1..=WRITTEN) => Slot::Second,
      _ => return Err(BlockError::Completion),
    };

    match self.0.record(slot) {
      Ok(_) => Ok(slot),
      Err(DuplicateCompletion) => Err(BlockError::Completion),
    }
  }

  pub fn check_status(written: u32, status: u8) -> Result<(), BlockError> {
    Transfer::Read(0).check_completion(written, status)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_out_of_order_completion_advances_the_ring_once() {
    let reads = UsedReads::from(Completions::Waiting);
    assert_eq!(reads.next_entry(3), Err(BlockError::Completion));
    assert_eq!(reads.next_entry(2), Ok(Some(FIRST_USED_ENTRY)));
    assert!(matches!(
      reads.slot(DescriptorHead(3), WRITTEN),
      Ok(Slot::Second)
    ));
    assert!(matches!(
      reads.slot(DescriptorHead(0x1_0003), WRITTEN),
      Err(BlockError::Completion)
    ));
    assert_eq!(UsedReads::check_status(1, 0), Err(BlockError::Completion));
    assert_eq!(reads.next_entry(2), Ok(Some(FIRST_USED_ENTRY)));
    assert_eq!(UsedReads::check_status(WRITTEN, 0), Ok(()));

    let after_second = UsedReads::from(Completions::Second);
    assert!(matches!(
      after_second.slot(DescriptorHead(3), WRITTEN),
      Err(BlockError::Completion)
    ));
    assert_eq!(after_second.next_entry(2), Ok(Some(SECOND_USED_ENTRY)));
    assert_eq!(UsedReads::from(Completions::Both).next_entry(2), Ok(None));
  }
}
