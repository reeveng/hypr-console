//! A single durable document record on a dedicated QEMU scratch disk.
//! The block grant exposes only the two record sectors, one per request.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
mod queue;
mod record;
use queue::{Port, Queue};

use console_core_computer_concepts::Equality;
use console_core_state_machine::{Never, portable::Effect};
use console_kernel::document_store::{Commit, Document, OperationIdentifier, publish};
use console_kernel::paravirtual_devices::block::Slot;
use console_kernel::paravirtual_devices::block::split_queue::{
  AVAILABLE, AVAILABLE_INDEX, DmaBase, PAGE_BYTES, QUEUE_SIZE, SectorData, SlotLayout, Transfer,
  USED_INDEX,
};
use console_program_contract::services::storage::{Block, BlockDevice};
use core::sync::atomic::{Ordering, fence};

use super::{Completion, Device, Error, Media, READ_POLLS, Register, dma_base, select_device};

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

#[must_use = "run on the recovery disk"]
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

struct Pair<'a> {
  disk: &'a mut Disk,
  first: u64,
  second: u64,
}

impl Pair<'_> {
  fn sector(&self, start: Block) -> Result<u64, Error> {
    match start {
      Block(0) => Ok(self.first),
      Block(1) => Ok(self.second),
      Block(2..) => Err(Error::Media(super::MediaError::Record)),
    }
  }
}

impl BlockDevice for Pair<'_> {
  type Error = Error;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Error> {
    let number = self.sector(start)?;
    let target =
      <&mut SectorData>::try_from(into).map_err(|_| Error::Media(super::MediaError::Record))?;
    let payload = self.disk.transfer(Transfer::Read(number), [0; 512])?;
    *target = payload;
    Ok(())
  }

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Error> {
    let number = self.sector(start)?;
    let payload =
      SectorData::try_from(bytes).map_err(|_| Error::Media(super::MediaError::Record))?;
    let _written = self.disk.transfer(Transfer::Write(number), payload)?;
    Ok(())
  }

  fn flush(&mut self) -> Result<(), Error> {
    let _flushed = self.disk.transfer(Transfer::Flush, [0; 512])?;
    Ok(())
  }
}

impl Disk {
  fn primary(&mut self) -> Result<Pair<'_>, Never> {
    Ok(Pair {
      disk: self,
      first: RECORD_SECTOR,
      second: SELECTOR_SECTOR,
    })
  }
}

impl BlockDevice for Disk {
  type Error = Error;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Error> {
    let Ok(mut pair) = self.primary();
    pair.read_blocks(start, into)
  }

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Error> {
    let Ok(mut pair) = self.primary();
    pair.write_blocks(start, bytes)
  }

  fn flush(&mut self) -> Result<(), Error> {
    let Ok(mut pair) = self.primary();
    pair.flush()
  }
}

#[cfg(feature = "consoleos")]
pub(crate) mod files;

fn open(signature: [u8; 8]) -> Result<Disk, Error> {
  let (disk, found) = read_header()?;

  match Equality::from(found == signature) {
    Equality::Equal => Ok(disk),
    Equality::Unequal => Err(Error::Media(super::MediaError::Record)),
  }
}

fn open_disk() -> Result<(Disk, SectorData), Error> {
  let function = select_device()?;
  let base = dma_base()?;
  let device = Device::open(function, base, Completion::Polling, Media::Writable)?;
  let mut disk = Disk {
    device,
    queue: Queue::Available(0),
  };
  let empty = [0; 512];
  let fixture = disk.transfer(Transfer::Read(0), empty)?;
  Ok((disk, fixture))
}

fn read_header() -> Result<(Disk, [u8; 8]), Error> {
  let (disk, fixture) = open_disk()?;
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
  queue: Queue,
  device: Device,
}

impl Disk {
  fn transfer(&mut self, request: Transfer, data: SectorData) -> Result<SectorData, Error> {
    let Ok(layout) = SlotLayout::for_slot(Slot::First);
    let mut port = LocalPort {
      device: &mut self.device,
      layout,
      ring_slot: 0,
    };
    self
      .queue
      .transfer(request, data, READ_POLLS)
      .run(&mut port)
      .map_err(Error::Read)
  }
}

struct LocalPort<'a> {
  device: &'a mut Device,
  layout: SlotLayout,
  ring_slot: u64,
}

impl Port for LocalPort<'_> {
  fn submit(
    &mut self,
    (current, next): (u16, u16),
    request: Transfer,
    data: SectorData,
  ) -> Result<u16, Never> {
    let layout = &self.layout;
    let Ok(chain) = layout.transfer(DmaBase(self.device.dma.0), request);
    let Ok(()) =
      super::LocalDeviceAccess::run(self.device.dma.write(layout.header, chain.header));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(layout.payload, data));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(layout.response, u8::MAX));

    for (offset, descriptor) in chain.descriptors {
      let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(offset, descriptor));
    }

    self.ring_slot = u64::from(current).rem_euclid(u64::from(QUEUE_SIZE));
    let available = AVAILABLE
      .within_limits_add(4)
      .within_limits_add(self.ring_slot.within_limits_multiply(2));
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(available, chain.head));
    fence(Ordering::SeqCst);
    let Ok(()) = super::LocalDeviceAccess::run(self.device.dma.write(AVAILABLE_INDEX, next));
    fence(Ordering::SeqCst);
    let Ok(()) =
      super::LocalDeviceAccess::run(self.device.ports.write(Register::QUEUE_NOTIFY, 0));

    Ok(chain.head)
  }

  fn produced(&mut self) -> Result<u16, Never> {
    super::LocalDeviceAccess::run(self.device.dma.read::<u16, _>(USED_INDEX))
  }

  fn completion(&mut self) -> Result<queue::Completion, Never> {
    fence(Ordering::SeqCst);
    let entry = PAGE_BYTES
      .within_limits_add(4)
      .within_limits_add(self.ring_slot.within_limits_multiply(8));
    let Ok(id) = super::LocalDeviceAccess::run(self.device.dma.read::<u32, _>(entry));
    let Ok(written) =
      super::LocalDeviceAccess::run(self.device.dma.read::<u32, _>(entry.within_limits_add(4)));
    let Ok(status) =
      super::LocalDeviceAccess::run(self.device.dma.read::<u8, _>(self.layout.response));
    Ok(queue::Completion {
      id,
      written,
      status,
    })
  }

  fn payload(&mut self) -> Result<SectorData, Never> {
    super::LocalDeviceAccess::run(self.device.dma.read::<SectorData, _>(self.layout.payload))
  }
}

#[cfg(feature = "native-hibernation")]
pub(crate) mod hibernation;

#[cfg(feature = "native-session")]
pub(crate) mod installation;

#[cfg(any(feature = "native-session", feature = "consoleos"))]
use alloc::vec::Vec;
#[cfg(any(feature = "native-session", feature = "consoleos"))]
const FIRST_SECTOR: u64 = 16;
#[cfg(any(feature = "native-session", feature = "consoleos"))]
const EMPTY: SectorData = [0; 512];

#[cfg(feature = "consoleos")]
#[doc = "The disposable preparation image has no user data. Wait for a new session header before admission."]
fn session_header(disk: &mut Disk, header: SectorData) -> Result<SectorData, Error> {
  match header.first_chunk::<8>() {
    Some(b"CONSWARM") => wait_for_session(disk),
    Some(_) | None => Ok(header),
  }
}

#[cfg(feature = "consoleos")]
fn wait_for_session(disk: &mut Disk) -> Result<SectorData, Error> {
  let Ok(()) = crate::input::line(format_args!("ConsoleOS waiting for session disk"));

  for _ in 0..32_768 {
    let current = poll_header(disk)?;

    match current.first_chunk::<8>() {
      Some(b"CONSWARM") => {}
      Some(_) | None => return Ok(current),
    }
  }

  Err(Error::Media(super::MediaError::Record))
}

#[cfg(feature = "consoleos")]
fn poll_header(disk: &mut Disk) -> Result<SectorData, Error> {
  for _ in 0..4096 {
    core::hint::spin_loop();
  }

  disk.transfer(Transfer::Read(0), EMPTY)
}

#[cfg(feature = "consoleos")]
fn session_disk(approved: &[u8]) -> Result<Disk, Error> {
  console_operating_system_consoleos::login::validate_image(approved)
    .map_err(|_| Error::Media(super::MediaError::UnapprovedImage))?;
  let (mut disk, initial) = open_disk()?;
  let header = session_header(&mut disk, initial)?;
  console_operating_system_consoleos::mounts::validate(&header)
    .map_err(|_| Error::Media(super::MediaError::Record))?;
  directories(&mut disk)?;
  Ok(disk)
}

#[cfg(feature = "consoleos")]
fn directories(disk: &mut Disk) -> Result<(), Error> {
  let sector = disk.transfer(Transfer::Read(2), EMPTY)?;
  let name = signature(&sector)?;
  (name == *b"APPS0004")
    .then_some(())
    .ok_or(Error::Media(super::MediaError::Record))
}

#[cfg(feature = "consoleos")]
impl From<console_operating_system_consoleos::login::Refused> for Error {
  fn from(reason: console_operating_system_consoleos::login::Refused) -> Self {
    use console_operating_system_consoleos::login::Refused;

    match reason {
      Refused::Program => Error::Media(super::MediaError::UnapprovedImage),
      Refused::Settings(_) => Error::Media(super::MediaError::Record),
    }
  }
}

#[cfg(feature = "consoleos")]
#[must_use = "provide the boot disk to validate and open the active home"]
pub(crate) fn mount_consoleos(
  approved: &[u8],
) -> impl Effect<
  (
    Vec<u8>,
    files::Home,
    console_operating_system_consoleos::login::Admission,
  ),
  Error,
  super::LocalBlockStorage,
> {
  move |_: &mut super::LocalBlockStorage| {
    let mut disk = session_disk(approved)?;
    let installed = read_program(&mut disk, approved)?;
    let sector = disk.transfer(Transfer::Read(1), EMPTY)?;
    let (admission, settings) =
      console_operating_system_consoleos::login::admit(approved, &installed, || {
        files::Home::mount(disk, &sector)
      })?;
    Ok((installed, settings, admission))
  }
}

#[cfg(any(feature = "native-session", feature = "consoleos"))]
#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "the boot loader reserves at most one checked page for the installed image before scheduling"
  )
)]
fn read_program(disk: &mut Disk, approved: &[u8]) -> Result<Vec<u8>, Error> {
  let mut program = Vec::new();
  program
    .try_reserve_exact(approved.len())
    .map_err(|_| Error::SubmissionBudget)?;

  for (number, chunk) in (FIRST_SECTOR..).zip(approved.chunks(512)) {
    let sector = disk.transfer(Transfer::Read(number), EMPTY)?;
    let bytes = sector
      .get(..chunk.len())
      .ok_or(Error::Media(super::MediaError::UnapprovedImage))?;
    program.extend_from_slice(bytes);
  }

  Ok(program)
}
