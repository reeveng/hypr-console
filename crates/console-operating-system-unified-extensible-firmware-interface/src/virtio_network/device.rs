//! QEMU transitional PCI, one owned descriptor on each split ring. The
//! first three pages contain the descriptor, available and used tables.
//! Page four is never loaned outside this queue or mapped into a client.
//! Every available slot refers to descriptor zero. The CPU writes sentinels
//! to retired rings and frames only after the hardware reset is verified.

use super::ring::{CAPACITY, Direction, HEADER, Invalid, MTU, Ring, SIZE};
use super::{Error, Frame};
use crate::pci::{self, Function, LocalConfiguration, Master, Scope};
use crate::virtio::{Dma, LocalDeviceAccess, Ports, Register};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_iteration::reject::*;
use console_core_networking::device::{Device, DeviceCapabilities, ReceiveToken, TransmitToken};
use console_core_networking::time::Instant;
use console_core_never::Never;
use console_core_number_conversion::index;
use core::sync::atomic::{Ordering, fence};

const PAGE: u64 = 4096;
const AVAILABLE: u64 = PAGE;
const USED: u64 = PAGE * 2;
const BUFFER: u64 = PAGE * 3;
const ARENA: u64 = PAGE * 4;
pub(super) const PAIR: u64 = ARENA * 2;
const FEATURE_MAC: u32 = 1 << 5;
const EMPTY: Frame = [0; 1524];

impl From<Invalid> for Error {
  fn from(_: Invalid) -> Self {
    Self::Completion
  }
}

struct Queue {
  memory: Dma,
  direction: Direction,
  ring: Ring,
}

impl Queue {
  fn install(base: u64, direction: Direction, ports: &Ports) -> Result<Self, Error> {
    let Ok(number) = direction.number();
    let Ok(()) = LocalDeviceAccess::run(ports.write(Register::QUEUE_SELECT, number));
    let Ok(size) = LocalDeviceAccess::run(ports.read(Register::QUEUE_SIZE));
    let Ok(current) = LocalDeviceAccess::run(ports.read(Register::QUEUE_PAGE));
    ((size, current) == (u32::from(SIZE), 0))
      .then_some(())
      .ok_or(Error::Queue)?;
    let page = u32::try_from(base.div_euclid(PAGE)).map_err(|_| Error::Queue)?;
    let mut memory = Dma(base);
    let Ok(()) = LocalDeviceAccess::run(memory.fill(0));
    let Ok(()) = LocalDeviceAccess::run(memory.write(AVAILABLE, 1_u16));
    let Ok(address) = memory.address(BUFFER);
    let [a, b, c, d, e, f, g, h] = address.to_le_bytes();
    let Ok(()) = LocalDeviceAccess::run(memory.write(0, u32::from_le_bytes([a, b, c, d])));
    let Ok(()) = LocalDeviceAccess::run(memory.write(4, u32::from_le_bytes([e, f, g, h])));
    let flags = match direction {
      Direction::Receive => 2_u16,
      Direction::Transmit => 0,
    };
    let Ok(()) = LocalDeviceAccess::run(memory.write(12, flags));
    fence(Ordering::SeqCst);
    let Ok(()) = LocalDeviceAccess::run(ports.write(Register::QUEUE_PAGE, page));
    Ok(Self {
      memory,
      direction,
      ring: Ring::default(),
    })
  }

  fn post(&mut self, ports: &Ports, length: u32) -> Result<(), Error> {
    let next = self.ring.post()?;
    let Ok(()) = LocalDeviceAccess::run(self.memory.write(8, length));
    fence(Ordering::SeqCst);
    let Ok(()) = LocalDeviceAccess::run(self.memory.write(AVAILABLE.within_limits_add(2), next));
    fence(Ordering::SeqCst);
    let Ok(number) = self.direction.number();
    let Ok(()) = LocalDeviceAccess::run(ports.write(Register::QUEUE_NOTIFY, number));
    Ok(())
  }

  fn poll(&mut self) -> Result<Option<u32>, Error> {
    let Ok(produced) =
      LocalDeviceAccess::run(self.memory.read::<u16, _>(USED.within_limits_add(2)));
    let available = self.ring.entry(produced)?;
    let slot = match available {
      Some(slot) => u64::from(slot),
      None => return Ok(None),
    };
    fence(Ordering::SeqCst);
    let entry = USED
      .within_limits_add(4)
      .within_limits_add(slot.within_limits_multiply(8));
    let Ok(head) = LocalDeviceAccess::run(self.memory.read::<u32, _>(entry));
    let Ok(length) =
      LocalDeviceAccess::run(self.memory.read::<u32, _>(entry.within_limits_add(4)));
    self
      .ring
      .complete(self.direction, produced, (head, length))?;
    Ok(Some(length))
  }
}

pub(super) struct Adapter {
  function: Function,
  ports: Ports,
  receive: Queue,
  transmit: Queue,
  incoming: Option<Incoming>,
  fault: Option<Error>,
}

fn select() -> Result<Function, Error> {
  let found = LocalConfiguration::run(pci::controllers(Scope::VirtualNetwork))
    .map_err(|_| Error::Discovery)?;
  let Ok(mut functions) = found.all();

  match (functions.next(), functions.next()) {
    (Some(function), None) => Ok(function),
    _ => Err(Error::Discovery),
  }
}

fn reset(function: Function, ports: &Ports) -> Result<(), Error> {
  let Ok(()) = LocalDeviceAccess::run(ports.write(Register::STATUS, 0));
  let Ok(()) = LocalConfiguration::run(function.io_master(Master::Disabled));

  for _ in 0..100_000 {
    let Ok(status) = LocalDeviceAccess::run(ports.read(Register::STATUS));

    match status {
      0 => return retired(function, ports),
      _ => core::hint::spin_loop(),
    }
  }

  Err(Error::Reset)
}

fn retired(function: Function, ports: &Ports) -> Result<(), Error> {
  let Ok(command) = LocalConfiguration::run(function.read(4));
  (command & 4 == 0).then_some(()).ok_or(Error::Reset)?;

  for number in [0, 1] {
    let Ok(()) = LocalDeviceAccess::run(ports.write(Register::QUEUE_SELECT, number));
    let Ok(page) = LocalDeviceAccess::run(ports.read(Register::QUEUE_PAGE));
    (page == 0).then_some(()).ok_or(Error::Reset)?;
  }

  fence(Ordering::SeqCst);
  Ok(())
}

impl Adapter {
  pub(super) fn open(base: u64) -> Result<Self, Error> {
    let function = select()?;
    let Ok(bar) = LocalConfiguration::run(function.io_bar());
    let port = bar
      .reject(|port| port.checked_add(25).is_none())
      .ok_or(Error::Discovery)?;
    let ports = Ports(port);
    let Ok(()) = LocalConfiguration::run(function.io_master(Master::Disabled));
    negotiate_queues(base, function, ports)
  }

  pub(super) fn close(self) -> Result<(), Error> {
    reset(self.function, &self.ports)
  }

  pub(super) fn transmitting(&self) -> Result<Option<u16>, Never> {
    self.transmit.ring.pending()
  }

  pub(super) fn poll(&mut self) -> Result<Option<()>, Error> {
    match self.fault.take() {
      Some(error) => return Err(error),
      None => {}
    }

    self.poll_queues()
  }

  fn poll_queues(&mut self) -> Result<Option<()>, Error> {
    let sent = self.transmit.poll()?;
    let received = self.receive.poll()?;

    match received {
      Some(length) => {
        let Ok(frame) = LocalDeviceAccess::run(self.receive.memory.read::<Frame, _>(BUFFER));
        self.incoming = Some(Incoming { frame, length });
        Ok(Some(()))
      }
      None => Ok(sent.map(|_| ())),
    }
  }
}

fn negotiate_queues(base: u64, function: Function, ports: Ports) -> Result<Adapter, Error> {
  reset(function, &ports)?;
  let Ok(()) = LocalDeviceAccess::run(ports.write(Register::STATUS, 3));
  let Ok(features) = LocalDeviceAccess::run(ports.read(Register::DEVICE_FEATURES));
  (features & FEATURE_MAC == FEATURE_MAC)
    .then_some(())
    .ok_or(Error::Discovery)?;
  let Ok(()) = LocalDeviceAccess::run(ports.write(Register::GUEST_FEATURES, FEATURE_MAC));
  let queues = install(base, &ports);
  let (receive, transmit) = match queues {
    Ok(pair) => pair,
    Err(error) => {
      reset(function, &ports)?;
      return Err(error);
    }
  };
  let Ok(()) = LocalConfiguration::run(function.io_master(Master::Enabled));
  let Ok(()) = LocalDeviceAccess::run(ports.write(Register::STATUS, 7));

  post_receive_buffer(function, ports, receive, transmit)
}

fn post_receive_buffer(
  function: Function,
  ports: Ports,
  mut receive: Queue,
  transmit: Queue,
) -> Result<Adapter, Error> {
  match receive.post(&ports, CAPACITY) {
    Ok(()) => {}
    Err(fault) => {
      reset(function, &ports)?;
      return Err(fault);
    }
  }

  Ok(Adapter {
    function,
    ports,
    receive,
    transmit,
    incoming: None,
    fault: None,
  })
}

fn install(rx: u64, ports: &Ports) -> Result<(Queue, Queue), Error> {
  let tx = rx.checked_add(ARENA).ok_or(Error::Queue)?;
  let receive = Queue::install(rx, Direction::Receive, ports)?;
  let transmit = Queue::install(tx, Direction::Transmit, ports)?;
  Ok((receive, transmit))
}

pub(super) struct Incoming {
  frame: Frame,
  length: u32,
}

impl ReceiveToken for Incoming {
  fn consume<T, F: FnOnce(&[u8]) -> T>(self, read: F) -> T {
    let Ok(end) = index(self.length);

    match self.frame.get(10..end) {
      Some(bytes) => read(bytes),
      None => read(&[]),
    }
  }
}

pub(super) struct Outgoing<'a>(&'a mut Adapter);

impl TransmitToken for Outgoing<'_> {
  fn consume<T, F: FnOnce(&mut [u8]) -> T>(self, length: u32, write: F) -> T {
    let mut frame = EMPTY;
    let size = length.within_limits_add(HEADER);
    let Ok(end) = index(size);
    let output = match frame.get_mut(10..end) {
      Some(bytes) => write(bytes),
      None => {
        self.0.fault = Some(Error::Frame);
        return write(&mut []);
      }
    };
    let Ok(()) = LocalDeviceAccess::run(self.0.transmit.memory.write(BUFFER, frame));
    self.0.fault = match self.0.transmit.post(&self.0.ports, size) {
      Ok(()) => None,
      Err(error) => Some(error),
    };
    output
  }
}

impl Device for Adapter {
  type ReceiveToken<'a> = Incoming;
  type TransmitToken<'a> = Outgoing<'a>;

  fn receive(&mut self, _: Instant) -> Option<(Incoming, Outgoing<'_>)> {
    let Ok(pending) = self.transmitting();

    pending.is_none().then_some(())?;
    let packet = self.incoming.take()?;

    match self.receive.post(&self.ports, CAPACITY) {
      Ok(()) => Some((packet, Outgoing(self))),
      Err(error) => {
        self.fault = Some(error);
        None
      }
    }
  }

  fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
    let Ok(pending) = self.transmitting();

    pending.is_none().then_some(Outgoing(self))
  }

  fn capabilities(&self) -> DeviceCapabilities {
    let mut capabilities = DeviceCapabilities::default();
    capabilities.max_transmission_unit = MTU;
    capabilities.max_burst_size = Some(1);
    capabilities
  }
}

const RETIRED: u32 = 0x5a5a_5a5a;
const SENTINEL: Frame = [0x5a; 1524];

pub(super) fn mark_retired(base: u64) -> Result<(), Error> {
  let tx = base.checked_add(ARENA).ok_or(Error::Allocation)?;

  for position in [base, tx] {
    let mut memory = Dma(position);
    let Ok(()) = LocalDeviceAccess::run(memory.fill(RETIRED));
    let Ok(()) = LocalDeviceAccess::run(memory.write(BUFFER, SENTINEL));
  }

  Ok(())
}

pub(super) fn verify_retired(base: u64) -> Result<(), Error> {
  let tx = base.checked_add(ARENA).ok_or(Error::Allocation)?;

  for position in [base, tx] {
    let memory = Dma(position);
    let Ok(clean) = LocalDeviceAccess::run(memory.filled_with(RETIRED));
    clean.ok_or(Error::Reset)?;
    let Ok(frame) = LocalDeviceAccess::run(memory.read::<Frame, _>(BUFFER));
    (frame == SENTINEL).then_some(()).ok_or(Error::Reset)?;
  }

  Ok(())
}
