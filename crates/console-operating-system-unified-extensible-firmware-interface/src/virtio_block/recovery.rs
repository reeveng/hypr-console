//! A single durable document record on a dedicated QEMU scratch disk.

use console_core_checksums::fnv1a;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_kernel::document_store::{Commit, Document, OperationIdentifier, Store};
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
const FIXTURE: [u8; 8] = *b"CONS-VM1";
const RECORD_SECTOR: u64 = 8;
const SIGNATURE: [u8; 8] = *b"CONSDOC1";
const INPUT: [u8; 8] = *b"document";

pub(in crate::virtio_block) fn require_flush(features: u32) -> Result<u32, Error> {
  match features & FLUSH {
    FLUSH => Ok(FLUSH),
    _ => Err(Error::Flush),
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
  let mut disk = open(FIXTURE)?;
  let empty = [0; 512];
  let sector = disk.transfer(Transfer::Read(RECORD_SECTOR), empty)?;
  let Ok(identifier) = OperationIdentifier::from_wire(9001);
  let operation = identifier.ok_or(Error::Record)?;
  let request = Document {
    operation,
    bytes: INPUT,
  };
  let mut store = decode(&sector)?;
  let Ok(result) = store.commit(request);
  let outcome = match result {
    Commit::Published => {
      let Ok(record) = encode(&store);
      let _record = disk.transfer(Transfer::Write(RECORD_SECTOR), record)?;
      let _flush = disk.transfer(Transfer::Flush, empty)?;
      Outcome::Published
    }
    Commit::Recovered => Outcome::Recovered,
    Commit::Conflict => return Err(Error::Record),
  };
  let () = disk.device.close()?;
  Ok(outcome)
}

fn encode(store: &Store) -> Result<SectorData, Never> {
  let Ok(record) = store.record();
  let Ok(checksum) = fnv1a::of64(&record);
  let mut sector = [0; 512];

  for (destination, source) in sector.iter_mut().zip(
    SIGNATURE
      .into_iter()
      .chain(record)
      .chain(checksum.to_le_bytes()),
  ) {
    *destination = source;
  }

  Ok(sector)
}

fn decode(sector: &SectorData) -> Result<Store, Error> {
  match Equality::from(*sector == [0; 512]) {
    Equality::Equal => return Ok(Store::default()),
    Equality::Unequal => {}
  }

  let (_, body) = sector.split_first_chunk::<8>().ok_or(Error::Record)?;
  let record = body.first_chunk::<16>().ok_or(Error::Record)?;
  let Ok(decoded) = Store::recover(*record);
  let Ok(canonical) = encode(&decoded);

  match Equality::from(*sector == canonical) {
    Equality::Equal => match decoded.published() {
      Ok(Some(_)) => Ok(decoded),
      Ok(None) => Err(Error::Record),
    },
    Equality::Unequal => Err(Error::Record),
  }
}

fn open(signature: [u8; 8]) -> Result<Disk, Error> {
  let function = select_device()?;
  let base = dma_base()?;
  let device = Device::open(function, base, Completion::Polling, Media::Writable)?;
  let mut disk = Disk { device, index: 0 };
  let empty = [0; 512];
  let fixture = disk.transfer(Transfer::Read(0), empty)?;
  let (prefix, rest) = fixture.split_first_chunk::<8>().ok_or(Error::Record)?;

  match Equality::from(*prefix == signature && rest.iter().all(|byte| *byte == 0)) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::Record),
  }

  Ok(disk)
}

struct Disk {
  device: Device,
  index: u16,
}

impl Disk {
  fn transfer(&mut self, request: Transfer, data: SectorData) -> Result<SectorData, Error> {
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
      .saturating_add(4)
      .saturating_add(ring_slot.saturating_mul(2));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(available, chain.head));
    let next = self.index.wrapping_add(1);
    fence(Ordering::SeqCst);
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(AVAILABLE_INDEX, next));
    fence(Ordering::SeqCst);
    let Ok(()) = super::LocalDeviceAccess::run(self.device.ports.write(Register::QueueNotify, 0));

    for _attempt in 0..READ_POLLS {
      let Ok(produced) =
        super::LocalDeviceAccess::run(self.device.dma.read::<u16, _>(USED_INDEX));

      match (produced == self.index, produced == next) {
        (_, true) => {
          fence(Ordering::SeqCst);
          let entry = PAGE_BYTES
            .saturating_add(4)
            .saturating_add(ring_slot.saturating_mul(8));
          let Ok(id) = super::LocalDeviceAccess::run(self.device.dma.read::<u32, _>(entry));
          let Ok(written) = super::LocalDeviceAccess::run(
            self.device.dma.read::<u32, _>(entry.saturating_add(4)),
          );
          let Ok(status) =
            super::LocalDeviceAccess::run(self.device.dma.read::<u8, _>(layout.response));
          let () = match Equality::from(id == u32::from(chain.head)) {
            Equality::Equal => {
              let () = request
                .check_completion(written, status)
                .map_err(Error::Read)?;
            }
            Equality::Unequal => return Err(Error::Read(BlockError::Completion)),
          };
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
}

#[cfg(feature = "native-hibernation")]
pub(crate) mod hibernation;
