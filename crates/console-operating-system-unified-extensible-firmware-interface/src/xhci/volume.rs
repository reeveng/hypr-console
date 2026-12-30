//! Read-only USB mass storage on the dedicated Q35 test controller.
//! One outstanding bulk-only command. No writes or arbitrary SCSI CDBs.
use super::regs::*;
use super::ring::{LocalControllerMemory, Ring, Trb, copy_buffer, cycle_count, read32, write32};
use super::{
  Controller, Device, Dma, EndpointContext, EndpointKind, Error, LocalConfiguration, Machine,
  Mapping, Pipe, Platform, Relation, Scope, SlotContext, TIMEOUT_CYCLES, acpi, amd_vi,
  clear_page, pci, poll_deadline,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_never::Never;

use crate::transfer::Part;
use console_core_state_machine::portable::Effect;
use core::task::Poll;

mod mount;
mod wire;
pub(crate) use mount::{Command, Notice};
use mount::{ReadError, Storage, Volume};

#[doc = "Endpoint 0x81."]
const IN: u8 = 3;
#[doc = "Endpoint 0x02."]
const OUT: u8 = 4;

struct Port {
  host: Controller,
  out: Ring,
  out_page: Mapping,
  tag: u32,
}

pub(crate) struct Drive {
  port: Option<Port>,
  volume: Volume<Device>,
}

impl Drive {
  pub(crate) fn new(machine: Machine, root: Option<acpi::Root>) -> Result<Self, Error> {
    let port = match (machine, root) {
      (Machine::Virtual, Some(table)) => Port::discover(table)?,
      (Machine::Physical, _) | (Machine::Virtual, None) => None,
    };
    Ok(Self {
      port,
      volume: Volume::default(),
    })
  }

  pub(crate) fn forget(&mut self) -> Result<(), Never> {
    self.volume.forget()
  }

  pub(crate) fn apply(&mut self, command: Command) -> Result<Notice, Error> {
    match &mut self.port {
      Some(port) => self.volume.dispatch(command).run(port),
      None => Ok(Notice::Missing),
    }
  }
}

impl Storage<Device> for Port {
  type Fault = Error;

  const RETIRED: Error = Error::Controller;

  fn attach(&mut self) -> Result<Option<Device>, Error> {
    self.attach_device()
  }

  fn connected(&mut self, device: Device) -> Result<Option<()>, Never> {
    self.present(device)
  }

  fn disable(&mut self, device: Device) -> Result<(), Error> {
    let _slot = self
      .host
      .command("retire USB volume", TRB_DISABLE_SLOT, device.slot, 0)?;
    Ok(())
  }

  fn block(&mut self, device: Device, part: Part) -> Result<[u8; 40], ReadError<Error>> {
    match self.read(device, part) {
      Ok(bytes) => Ok(bytes),
      Err(Error::Disconnected) => Err(ReadError::Disconnected),
      Err(fault) => Err(ReadError::Failed(fault)),
    }
  }
}

impl Port {
  fn discover(root: acpi::Root) -> Result<Option<Self>, Error> {
    match acpi::q35_power_button(root) {
      Ok(Some(())) => Self::new(root),
      Ok(None) => Ok(None),
      Err(_not_q35) => Ok(None),
    }
  }

  fn new(root: acpi::Root) -> Result<Option<Self>, Error> {
    let mut platform = Platform::new(Some(root), Machine::Virtual)?;

    match platform {
      Platform::Virtual => (),
      crate::xhci::Platform::Remapped { .. } | crate::xhci::Platform::Unavailable => {
        return Ok(None);
      }
    };

    Self::locate(&mut platform)
  }

  fn locate(platform: &mut Platform) -> Result<Option<Self>, Error> {
    let controllers = LocalConfiguration::run(pci::controllers(Scope::Emulated))
      .map_err(|_| Error::TooManyControllers)?;
    let Ok(all) = controllers.all();

    for pci in all {
      let Ok(id) = pci.requester();

      let Ok(owner) = crate::generation::CONTROLLERS.owner(id.0);

      match owner {
        super::Owner::Volume => {}
        super::Owner::Keyboard | super::Owner::Tablet => continue,
      }

      return Self::open(pci, platform).map(Some);
    }

    Ok(None)
  }

  fn open(function: pci::Function, platform: &mut Platform) -> Result<Self, Error> {
    let host = Controller::open(function, platform)?;
    let cpu = amd_vi::reserve(super::PAGE_BYTES).map_err(Error::Dma)?;
    let out_page = Mapping { cpu, bus: cpu };
    let Ok(out) = Ring::new(out_page);
    Ok(Self {
      host,
      out,
      out_page,
      tag: 0,
    })
  }

  fn present(&self, device: Device) -> Result<Option<()>, Never> {
    let Ok(register) = self.host.port(device.port);
    let Ok(bits) = LocalControllerMemory::run(read32(register));
    Ok((bits & (PORTSC_CONNECTED | PORTSC_CONNECTION_CHANGED) == PORTSC_CONNECTED).then_some(()))
  }

  fn attach_device(&mut self) -> Result<Option<Device>, Error> {
    for port in 1..=self.host.ports {
      let speed = self.host.reset_port(port)?;

      match speed {
        Some(3) => return self.enable(port).map(Some),
        Some(_) | None => {}
      }
    }

    Ok(None)
  }

  fn enable(&mut self, port: u8) -> Result<Device, Error> {
    let slot = self.host.command("enable volume", TRB_ENABLE_SLOT, 0, 0)?;
    (slot == 1).then_some(()).ok_or(Error::Controller)?;
    let device = Device {
      port,
      speed: 3,
      slot,
    };
    self.host.address_device(device, 64)?;
    self.configure(device)?;
    Ok(device)
  }

  fn configure(&mut self, device: Device) -> Result<(), Error> {
    let mut config = [0; 32];
    self.host.descriptor(device, 2, &mut config)?;

    wire::configuration(&config).map_err(|wire::Invalid| Error::Descriptor)?;
    let Ok(input) = self.host.dma.at(Dma::INPUT_CONTEXT);
    let Ok(()) = self.host.slot_context(
      device,
      SlotContext {
        last_endpoint: OUT,
        updates: 1 | 1_u32.wrapping_shl(u32::from(IN)) | 1_u32.wrapping_shl(u32::from(OUT)),
      },
    );
    let Ok(incoming) = self.host.dma.at(Dma::REPORTS);
    let Ok(()) = clear_page(incoming.cpu);
    let Ok(()) = clear_page(self.out_page.cpu);
    let Ok(rx) = Ring::new(incoming);
    let Ok(tx) = Ring::new(self.out_page);
    self.host.reports = rx;
    self.out = tx;
    let Ok(()) = self.endpoint(IN, EndpointKind::BulkIn, incoming);
    let Ok(()) = self.endpoint(OUT, EndpointKind::BulkOut, self.out_page);
    let _slot = self.host.command(
      "configure volume",
      TRB_CONFIGURE_ENDPOINT,
      device.slot,
      input.bus,
    )?;
    let _selected = self.host.request(device, [0, 9, 1, 0, 0, 0, 0, 0])?;
    Ok(())
  }

  fn endpoint(&self, id: u8, kind: EndpointKind, page: Mapping) -> Result<(), Never> {
    self.host.endpoint_context(EndpointContext {
      offset: self
        .host
        .context_size
        .within_limits_multiply(u64::from(id).within_limits_add(1)),
      kind,
      packet: 512,
      interval: 0,
      dequeue: page.bus,
    })
  }
}

impl Port {
  #[doc = "TEST UNIT READY reports the power-on unit attention of a new medium. Preserve the three-probe limit before the first read."]
  fn ready(&mut self, device: Device) -> Result<(), Error> {
    for _ in 0..3 {
      self.send(device, wire::Request::Ready)?;
      let ready = self.status(device)?;

      match ready {
        0 => break,
        1.. => {}
      }
    }

    Ok(())
  }

  fn read(&mut self, device: Device, part: Part) -> Result<[u8; 40], Error> {
    match part {
      Part::First => self.ready(device)?,
      Part::Last => {}
    }

    self.send(device, wire::Request::Read(part))?;
    self.receive(device)
  }

  fn receive(&mut self, device: Device) -> Result<[u8; 40], Error> {
    self.transfer(device, IN, 512)?;
    let Ok(buffer) = self.host.dma.at(Dma::BUFFER);
    let mut block = [0; 512];
    let Ok(()) = LocalControllerMemory::run(copy_buffer(buffer.cpu, &mut block));

    let status = self.status(device)?;
    (status == 0).then_some(()).ok_or(Error::Descriptor)?;

    wire::payload(&block).map_err(|wire::Invalid| Error::Descriptor)
  }

  fn send(&mut self, device: Device, request: wire::Request) -> Result<(), Error> {
    let next_tag = self.tag.checked_add(1).ok_or(Error::Controller)?;
    self.tag = next_tag;
    let Ok(cbw) = request.wrapper(next_tag);
    let Ok(buffer) = self.host.dma.at(Dma::BUFFER);

    for (offset, word) in (0u64..32).step_by(4).zip(cbw.as_chunks::<4>().0) {
      let Ok(place) = buffer.at(offset);
      let Ok(()) = LocalControllerMemory::run(write32(place.cpu, u32::from_le_bytes(*word)));
    }

    self.transfer(device, OUT, 31)
  }

  fn status(&mut self, device: Device) -> Result<u8, Error> {
    self.transfer(device, IN, 13)?;
    let Ok(buffer) = self.host.dma.at(Dma::BUFFER);
    let mut wrapper = [0; 13];
    let Ok(()) = LocalControllerMemory::run(copy_buffer(buffer.cpu, &mut wrapper));

    wire::status(wrapper, self.tag).map_err(|wire::Invalid| Error::Descriptor)
  }

  fn transfer(&mut self, device: Device, endpoint: u8, bytes: u32) -> Result<(), Error> {
    let Ok(present) = self.present(device);
    present.ok_or(Error::Disconnected)?;
    let Ok(buffer) = self.host.dma.at(Dma::BUFFER);
    let Ok(normal) = trb_type_field(TRB_NORMAL);
    let ring = match endpoint {
      IN => &mut self.host.reports,
      OUT => &mut self.out,
      _ => return Err(Error::Controller),
    };
    let Ok([address]) = LocalControllerMemory::run(ring.append([Trb {
      parameter: buffer.bus,
      status: bytes,
      control: normal | TRB_IOC | TRB_ISP,
    }]));
    let pipe = Pipe {
      slot: device.slot,
      endpoint,
    };
    let Ok(()) = self.host.ring_doorbell(pipe);
    self.await_bulk(pipe, device, address)
  }

  fn check_transfer(pipe: Pipe, event: Option<Trb>, address: u64) -> Result<Poll<()>, Error> {
    let transfer = match event {
      Some(transfer) => transfer,
      None => return Ok(Poll::Pending),
    };
    let Ok(relation) = pipe.accepts(transfer);

    match relation {
      Relation::Other => Ok(Poll::Pending),
      Relation::Same => Self::completion(transfer, address),
    }
  }

  fn completion(transfer: Trb, address: u64) -> Result<Poll<()>, Error> {
    let Ok(code) = trb_completion_of(transfer.status);
    let Ok(residual) = trb_residual_of(transfer.status);
    ((transfer.parameter, code, residual) == (address, COMP_SUCCESS, 0))
      .then_some(Poll::Ready(()))
      .ok_or(Error::Completion("USB bulk transfer", code))
  }

  fn poll_bulk(&mut self, pipe: Pipe, device: Device, address: u64) -> Result<Poll<()>, Error> {
    let Ok(present) = self.present(device);
    present.ok_or(Error::Disconnected)?;
    let event = self.host.next_event()?;
    Self::check_transfer(pipe, event, address)
  }

  fn await_bulk(&mut self, pipe: Pipe, device: Device, address: u64) -> Result<(), Error> {
    let Ok(started) = LocalControllerMemory::run(cycle_count());

    for _ in 0..TIMEOUT_CYCLES {
      let progress = self.poll_bulk(pipe, device, address)?;

      match progress {
        Poll::Ready(()) => return Ok(()),
        Poll::Pending => poll_deadline(started, "USB bulk transfer")?,
      }
    }

    Err(Error::Timeout("USB bulk transfer"))
  }
}
