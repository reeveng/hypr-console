//! A single durable document record on a dedicated QEMU scratch disk.
//! The block grant exposes only the two record sectors, one per request.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
mod record;

use console_core_computer_concepts::Equality;
use console_program_contract::services::storage::{Block, BlockDevice};
use console_core_state_machine::portable::Effect;
use console_kernel::document_store::{Commit, Document, OperationIdentifier, publish};
use console_kernel::paravirtual_devices::block::Slot;
use console_kernel::paravirtual_devices::block::split_queue::{
  AVAILABLE, AVAILABLE_INDEX, DmaBase, PAGE_BYTES, QUEUE_SIZE, SectorData, SlotLayout, Transfer,
  USED_INDEX,
};
use core::sync::atomic::{Ordering, fence};

use super::{
  BlockError, Completion, Device, Error, Media, READ_POLLS, Register, dma_base, select_device,
};

const FLUSH: u32 = 1 << 9;
const FIXTURE: [u8; 8] = *b"CONS-VM2";
const RECORD_SECTOR: u64 = 8;
const SELECTOR_SECTOR: u64 = 9;
const INPUT: [u8; 8] = *b"document";

pub(in crate::virtio_block) fn require_flush(features: u32) -> Result<u32, Error> {
  match features & FLUSH {
    FLUSH => Ok(FLUSH),
    _ => Err(Error::Media(super::MediaError::Flush)),
  }
}

pub(crate) enum Outcome {
  Published,
  Recovered,
}

#[must_use]
pub(crate) fn check<Storage: super::BlockStorage>()
-> impl console_core_state_machine::portable::Effect<Outcome, Error, Storage> {
  Storage::recover
}

pub(super) fn check_local() -> Result<Outcome, Error> {
  let disk = open(FIXTURE)?;
  let mut volume = record::Volume(disk);
  let Ok(identifier) = OperationIdentifier::from_wire(9001);
  let operation = identifier.ok_or(Error::Media(super::MediaError::Record))?;
  let request = Document {
    operation,
    bytes: INPUT,
  };
  let result = publish(request).run(&mut volume)?;
  volume.close()?;

  check_disk(result)
}

fn check_disk(result: Commit) -> Result<Outcome, Error> {
  match result {
    Commit::Published => Ok(Outcome::Published),
    Commit::Recovered => Ok(Outcome::Recovered),
    Commit::Conflict => Err(Error::Media(super::MediaError::Record)),
  }
}

pub(crate) type Volume = record::Volume<Disk>;

impl Volume {
  pub(crate) fn close(&mut self) -> Result<(), Error> {
    self.0.device.close()
  }
}

impl From<record::Damaged> for Error {
  fn from(_: record::Damaged) -> Self {
    Self::Media(super::MediaError::Record)
  }
}

fn sector(start: Block) -> Result<u64, Error> {
  match start {
    Block(0) => Ok(RECORD_SECTOR),
    Block(1) => Ok(SELECTOR_SECTOR),
    Block(2..) => Err(Error::Media(super::MediaError::Record)),
  }
}

impl BlockDevice for Disk {
  type Error = Error;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Error> {
    let number = sector(start)?;
    let target =
      <&mut SectorData>::try_from(into).map_err(|_| Error::Media(super::MediaError::Record))?;
    let payload = self.transfer(Transfer::Read(number), [0; 512])?;
    *target = payload;
    Ok(())
  }

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Error> {
    let number = sector(start)?;
    let payload =
      SectorData::try_from(bytes).map_err(|_| Error::Media(super::MediaError::Record))?;
    let _written = self.transfer(Transfer::Write(number), payload)?;
    Ok(())
  }

  fn flush(&mut self) -> Result<(), Error> {
    let _flushed = self.transfer(Transfer::Flush, [0; 512])?;
    Ok(())
  }
}

fn open(signature: [u8; 8]) -> Result<Disk, Error> {
  let (disk, found) = read_header()?;

  match Equality::from(found == signature) {
    Equality::Equal => Ok(disk),
    Equality::Unequal => Err(Error::Media(super::MediaError::Record)),
  }
}

fn read_header() -> Result<(Disk, [u8; 8]), Error> {
  let function = select_device()?;
  let base = dma_base()?;
  let device = Device::open(function, base, Completion::Polling, Media::Writable)?;
  let mut disk = Disk { device, index: 0 };
  let empty = [0; 512];
  let fixture = disk.transfer(Transfer::Read(0), empty)?;
  let signature = signature(&fixture)?;

  Ok((disk, signature))
}

fn signature(fixture: &SectorData) -> Result<[u8; 8], Error> {
  let (prefix, rest) = fixture
    .split_first_chunk::<8>()
    .ok_or(Error::Media(super::MediaError::Record))?;

  match Equality::from(rest.iter().all(|byte| *byte == 0)) {
    Equality::Equal => Ok(*prefix),
    Equality::Unequal => Err(Error::Media(super::MediaError::Record)),
  }
}

pub(crate) struct Disk {
  device: Device,
  index: u16,
}

impl Disk {
  fn transfer(&mut self, request: Transfer, data: SectorData) -> Result<SectorData, Error> {
    let Ok((layout, head, ring_slot, next)) = self.submit(request, data);

    for _attempt in 0..READ_POLLS {
      let Ok(produced) =
        super::LocalDeviceAccess::run(self.device.dma.read::<u16, _>(USED_INDEX));

      match (produced == self.index, produced == next) {
        (_, true) => {
          fence(Ordering::SeqCst);
          let entry = PAGE_BYTES
            .within_limits_add(4)
            .within_limits_add(ring_slot.within_limits_multiply(8));
          let Ok(id) = super::LocalDeviceAccess::run(self.device.dma.read::<u32, _>(entry));
          let Ok(written) = super::LocalDeviceAccess::run(
            self.device.dma.read::<u32, _>(entry.within_limits_add(4)),
          );
          let Ok(status) =
            super::LocalDeviceAccess::run(self.device.dma.read::<u8, _>(layout.response));
          check_used(request, (id, u32::from(head)), written, status)?;
          self.index = next;
          let Ok(payload) =
            super::LocalDeviceAccess::run(self.device.dma.read::<SectorData, _>(layout.payload));
          return Ok(payload);
        }
        (true, false) => core::hint::spin_loop(),
        (false, false) => return Err(Error::Read(BlockError::Completion)),
      }
    }

    Err(Error::Read(BlockError::Timeout))
  }

  fn submit(
    &mut self,
    request: Transfer,
    data: SectorData,
  ) -> Result<(SlotLayout, u16, u64, u16), super::Never> {
    let Ok(layout) = SlotLayout::for_slot(Slot::First);
    let Ok(chain) = layout.transfer(DmaBase(self.device.dma.0), request);
    let Ok(()) =
      super::LocalDeviceAccess::run(self.device.dma.write(layout.header, chain.header));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(layout.payload, data));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(layout.response, u8::MAX));

    for (offset, descriptor) in chain.descriptors {
      let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(offset, descriptor));
    }

    let ring_slot = u64::from(self.index).rem_euclid(u64::from(QUEUE_SIZE));
    let available = AVAILABLE
      .within_limits_add(4)
      .within_limits_add(ring_slot.within_limits_multiply(2));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(available, chain.head));
    let next = self.index.wrapping_add(1);
    fence(Ordering::SeqCst);
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(AVAILABLE_INDEX, next));
    fence(Ordering::SeqCst);
    let Ok(()) =
      super::LocalDeviceAccess::run(self.device.ports.write(Register::QUEUE_NOTIFY, 0));

    Ok((layout, chain.head, ring_slot, next))
  }
}

#[cfg(feature = "native-hibernation")]
pub(crate) mod hibernation;

#[cfg(feature = "native-session")]
pub(crate) mod installation;

fn check_used(
  request: Transfer,
  (id, expected): (u32, u32),
  written: u32,
  status: u8,
) -> Result<(), Error> {
  (id == expected)
    .then_some(())
    .ok_or(Error::Read(BlockError::Completion))?;
  request
    .check_completion(written, status)
    .map_err(Error::Read)
}
