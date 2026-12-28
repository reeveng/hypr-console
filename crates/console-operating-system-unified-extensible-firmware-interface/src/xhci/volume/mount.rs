//! The mounted device owns its unfinished copy. Reopening the same device
//! preserves it, while logout discards it. A disconnect must disable its slot
//! before another attachment. A controller failure permanently retires the port.

use crate::transfer::{Part, Progress, Transfer};
use console_core_state_machine::{Never, portable::Effect};

pub(super) enum Volume<Device> {
  Detached(u64),
  Mounted(Attachment<Device>),
  Retired,
}

pub(super) struct Attachment<Device> {
  device: Device,
  generation: u64,
  transfer: Transfer,
}

impl<Device> Default for Volume<Device> {
  fn default() -> Self {
    Self::Detached(0)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Notice {
  Attached(u64),
  AlreadyOpen,
  Missing,
  Copy(Progress),
  Interrupted,
}

#[derive(Clone, Copy)]
pub(crate) enum Command {
  Open,
  Copy,
}

pub(super) enum ReadError<Fault> {
  Disconnected,
  Failed(Fault),
}

pub(super) trait Storage<Device> {
  type Fault;

  const RETIRED: Self::Fault;

  fn attach(&mut self) -> Result<Option<Device>, Self::Fault>;

  fn connected(&mut self, device: Device) -> Result<Option<()>, Never>;

  fn disable(&mut self, device: Device) -> Result<(), Self::Fault>;

  fn block(&mut self, device: Device, part: Part) -> Result<[u8; 40], ReadError<Self::Fault>>;
}

impl<Device: Copy> Volume<Device> {
  pub(super) fn forget(&mut self) -> Result<(), Never> {
    match self {
      Self::Mounted(active) => active.transfer = Transfer::default(),
      Self::Detached(_) | Self::Retired => {}
    }

    Ok(())
  }

  #[must_use = "run on the port that owns this device"]
  pub(super) fn dispatch<Port: Storage<Device>>(
    &mut self,
    command: Command,
  ) -> impl Effect<Notice, Port::Fault, Port> {
    move |port: &mut Port| {
      let previous = core::mem::replace(self, Self::Retired);
      let (next, notice) = previous.step(command, port)?;
      *self = next;
      Ok(notice)
    }
  }

  fn step<Port: Storage<Device>>(
    self,
    command: Command,
    port: &mut Port,
  ) -> Result<(Self, Notice), Port::Fault> {
    match self {
      Self::Detached(last) => Self::open(last, command, port),
      Self::Mounted(active) => active.step(command, port),
      Self::Retired => Err(Port::RETIRED),
    }
  }

  fn open<Port: Storage<Device>>(
    last: u64,
    command: Command,
    port: &mut Port,
  ) -> Result<(Self, Notice), Port::Fault> {
    let candidate = match command {
      Command::Copy => return Ok((Self::Detached(last), Notice::Missing)),
      Command::Open => port.attach()?,
    };
    Self::attached::<Port>(last, candidate)
  }

  fn attached<Port: Storage<Device>>(
    last: u64,
    candidate: Option<Device>,
  ) -> Result<(Self, Notice), Port::Fault> {
    let device = match candidate {
      Some(device) => device,
      None => return Ok((Self::Detached(last), Notice::Missing)),
    };
    let generation = last.checked_add(1).ok_or(Port::RETIRED)?;
    let mounted = Self::Mounted(Attachment {
      device,
      generation,
      transfer: Transfer::default(),
    });
    Ok((mounted, Notice::Attached(generation)))
  }
}

impl<Device: Copy> Attachment<Device> {
  fn step<Port: Storage<Device>>(
    self,
    command: Command,
    port: &mut Port,
  ) -> Result<(Volume<Device>, Notice), Port::Fault> {
    let Ok(present) = port.connected(self.device);

    match (present, command) {
      (None, _) => self.detach(port),
      (Some(()), Command::Open) => Ok((Volume::Mounted(self), Notice::AlreadyOpen)),
      (Some(()), Command::Copy) => self.copy(port),
    }
  }

  fn copy<Port: Storage<Device>>(
    mut self,
    port: &mut Port,
  ) -> Result<(Volume<Device>, Notice), Port::Fault> {
    let device = self.device;
    let read = self
      .transfer
      .advance(|storage: &mut Port, part| storage.block(device, part));

    match read.run(port) {
      Ok(progress) => Ok((Volume::Mounted(self), Notice::Copy(progress))),
      Err(ReadError::Disconnected) => self.detach(port),
      Err(ReadError::Failed(error)) => Err(error),
    }
  }

  fn detach<Port: Storage<Device>>(
    self,
    port: &mut Port,
  ) -> Result<(Volume<Device>, Notice), Port::Fault> {
    port.disable(self.device)?;
    Ok((Volume::Detached(self.generation), Notice::Interrupted))
  }
}
