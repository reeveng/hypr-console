//! A polled xHCI boot-keyboard driver for QEMU and AMD Phoenix.
//!
//! The ring setup, controller commands and USB enumeration are adapted from
//! the nos USB driver. See `docs/third-party/nos.txt`. AMD-Vi grants physical USB
//! controllers DMA access to the pages they were allocated at boot.
//! Enumeration releases each rejected device before resetting the next port,
//! so one slot is enough. Startup enables bus mastering before writing the
//! event segment table base, which can trigger a DMA read immediately.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
mod legacy;

use console_operating_system_consoleos::input::controllers::Owner;

const _: () = assert!(core::mem::size_of::<*const u8>() == core::mem::size_of::<u64>());
mod regs;
mod ring;
mod tablet;
#[cfg(feature = "installed-generation")]
pub(super) mod volume;
pub(super) use tablet::Tablet;

use console_core_computer_concepts::Equality;
use core::arch::x86_64::_rdtsc;
use core::fmt;
use core::mem::offset_of;
use core::ptr;

use console_core_never::Never;
use console_core_state_machine::portable::Effect;

use console_kernel::amd_vi_tables::PhysicalPages;
use console_operating_system_consoleos::input::{BootReport, Endpoint};

use crate::pci::{self, Function, LocalConfiguration, Master, Scope};
use crate::{acpi, amd_vi, ivrs};

use self::regs::*;
use self::ring::{
  LocalControllerMemory, Mapping, Quadword, RING_LENGTH, Ring, Trb, copy_buffer, cycle_count,
  read32, write32,
};

const PAGE_BYTES: u64 = 4096;
const BAR_BYTES: u64 = 0x4000;
const FIXED_DMA_BYTES: u64 = 40_960;
const _: [(); 40_960] = [(); size_of::<Dma>()];
const TIMEOUT_CYCLES: u64 = 6_000_000_000;

const PORT_WRITE_ACTIONS: u32 = (1 << 1) | PORTSC_RESET | (1 << 16) | 0x00fe_0000 | (1 << 31);

#[repr(C, align(4096))]
struct Page([u8; 4096]);

#[repr(C)]
struct Dma {
  context_addresses: Page,
  commands: Page,
  events: Page,
  segments: Page,
  input_context: Page,
  device_context: Page,
  control_transfer: Page,
  reports: Page,
  buffer: Page,
  scratch_addresses: Page,
}

impl Dma {
  const CONTEXT_ADDRESSES: u64 =
    u64::from_le_bytes(offset_of!(Self, context_addresses).to_le_bytes());
  const COMMANDS: u64 = u64::from_le_bytes(offset_of!(Self, commands).to_le_bytes());
  const EVENTS: u64 = u64::from_le_bytes(offset_of!(Self, events).to_le_bytes());
  const SEGMENTS: u64 = u64::from_le_bytes(offset_of!(Self, segments).to_le_bytes());
  const INPUT_CONTEXT: u64 = u64::from_le_bytes(offset_of!(Self, input_context).to_le_bytes());
  const DEVICE_CONTEXT: u64 = u64::from_le_bytes(offset_of!(Self, device_context).to_le_bytes());
  const CONTROL_TRANSFER: u64 =
    u64::from_le_bytes(offset_of!(Self, control_transfer).to_le_bytes());
  const REPORTS: u64 = u64::from_le_bytes(offset_of!(Self, reports).to_le_bytes());
  const BUFFER: u64 = u64::from_le_bytes(offset_of!(Self, buffer).to_le_bytes());
  const SCRATCH_ADDRESSES: u64 =
    u64::from_le_bytes(offset_of!(Self, scratch_addresses).to_le_bytes());
}

#[derive(Debug)]
pub(super) enum Error {
  Registers,
  Allocation,
  Timeout(&'static str),
  Controller,
  Completion(&'static str, u32),
  Descriptor,
  Disconnected,
  Acpi(acpi::Error),
  Ivrs(ivrs::Error),
  Dma(amd_vi::Error),
  TooManyControllers,
  InputQueue,
}

impl fmt::Display for Error {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Registers => out.write_str("unsupported controller registers"),
      Self::Allocation => out.write_str("unable to reserve identity-mapped DMA pages"),
      Self::Timeout(at) => write!(out, "timed out during {at}"),
      Self::Controller => out.write_str("the controller reported a host error"),
      Self::Completion(..)
      | Self::Descriptor
      | Self::Disconnected
      | Self::Acpi(..)
      | Self::Ivrs(..)
      | Self::Dma(..)
      | Self::TooManyControllers
      | Self::InputQueue => self.write_device_error(out),
    }
  }
}

impl Error {
  fn write_device_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Completion(at, code) => write!(out, "{at} returned xHCI completion {code}"),
      Self::Descriptor => out.write_str("the USB device returned an invalid descriptor"),
      Self::Disconnected => out.write_str("the USB keyboard disconnected"),
      Self::Acpi(error) => write!(out, "{error}"),
      Self::Registers
      | Self::Allocation
      | Self::Timeout(..)
      | Self::Controller
      | Self::Ivrs(..)
      | Self::Dma(..)
      | Self::TooManyControllers
      | Self::InputQueue => self.write_platform_error(out),
    }
  }
}

impl Error {
  fn write_platform_error(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Ivrs(error) => write!(out, "{error}"),
      Self::Dma(error) => write!(out, "{error}"),
      Self::TooManyControllers => {
        out.write_str("too many xHCI controllers for the diagnostic preview")
      }
      Self::InputQueue => out.write_str("the diagnostic keyboard queue rejected an event"),
      Self::Registers
      | Self::Allocation
      | Self::Timeout(..)
      | Self::Controller
      | Self::Completion(..)
      | Self::Descriptor
      | Self::Disconnected
      | Self::Acpi(..) => Err(fmt::Error),
    }
  }
}

#[derive(Clone, Copy)]
enum Protocol {
  Keys,
  Tablet,
}

struct Controller {
  protocol: Protocol,
  pci: Function,
  operational: u64,
  interrupter: u64,
  doorbells: u64,
  ports: u8,
  context_size: u64,
  dma: Mapping,
  scratchpads: u16,
  commands: Ring,
  events: Ring,
  control: Ring,
  reports: Ring,
}

#[derive(Clone, Copy)]
struct Device {
  port: u8,
  speed: u8,
  slot: u8,
}

pub(super) struct Keyboard {
  controller: Controller,
  platform: Platform,
  device: Device,
  dci: u8,
  pending: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Machine {
  Virtual,
  Physical,
}

enum Platform {
  Remapped {
    unit: ivrs::Unit<'static>,
    active: Option<amd_vi::Remapper>,
  },
  Virtual,
  Unavailable,
}

impl Platform {
  fn new(root: Option<acpi::Root>, machine: Machine) -> Result<Self, Error> {
    let fallback = match machine {
      Machine::Virtual => Self::Virtual,
      Machine::Physical => Self::Unavailable,
    };
    firmware_tables(root, fallback)
  }

  fn candidate(&self, pci: Function) -> Result<ivrs::Coverage, Error> {
    let Ok(requester) = pci.requester();

    match self {
      Self::Remapped { unit, .. } => unit.covers(requester).map_err(Error::Ivrs),
      Self::Virtual => {
        let Ok(owner) = crate::generation::CONTROLLERS.owner(requester.0);

        match owner {
          Owner::Keyboard => Ok(ivrs::Coverage::Assigned),
          Owner::Tablet | Owner::Volume => Ok(ivrs::Coverage::Skipped),
        }
      }
      Self::Unavailable => Ok(ivrs::Coverage::Skipped),
    }
  }

  fn map(&mut self, pci: Function, pages: PhysicalPages) -> Result<Mapping, Error> {
    let Ok(requester) = pci.requester();
    let cpu = pages.base;
    let bus = match self {
      Self::Remapped { unit, active, .. } => {
        let remapper = start_remapper(unit, active)?;
        let mapped = remapper.grant(requester, pages).map_err(Error::Dma);
        let amd_vi::Mapped(bus) = mapped?;

        bus
      }
      Self::Virtual => pages.base,
      Self::Unavailable => return Err(Error::Registers),
    };

    Ok(Mapping { cpu, bus })
  }

  fn revoke(&mut self) -> Result<(), Error> {
    match self {
      Self::Remapped {
        active: Some(unit), ..
      } => unit.revoke().map_err(Error::Dma),
      Self::Remapped { active: None, .. } | Self::Virtual | Self::Unavailable => Ok(()),
    }
  }
}

fn firmware_tables(root: Option<acpi::Root>, fallback: Platform) -> Result<Platform, Error> {
  let mut hardware_description = match root {
    Some(value) => value,
    None => return Ok(fallback),
  };
  let reported = acpi::input_output_virtualization_table()
    .run(&mut hardware_description)
    .map_err(Error::Acpi);
  let tables = reported?;
  let table = match tables {
    Some(table) => table,
    None => return Ok(fallback),
  };
  let routing = ivrs::Ivrs::new(table).map_err(Error::Ivrs);
  select_remapper(fallback, routing)
}

fn select_remapper(
  fallback: Platform,
  routing: Result<ivrs::Ivrs<'static>, Error>,
) -> Result<Platform, Error> {
  let ivrs = routing?;
  let topology = ivrs.unit().map_err(Error::Ivrs);
  let selected = topology?;

  Ok(match selected {
    Some(unit) => Platform::Remapped { unit, active: None },
    None => fallback,
  })
}

fn start_remapper<'a>(
  unit: &mut ivrs::Unit<'static>,
  active: &'a mut Option<amd_vi::Remapper>,
) -> Result<&'a mut amd_vi::Remapper, Error> {
  let remapper = match active {
    Some(remapper) => remapper,
    None => {
      let started = amd_vi::Remapper::start(*unit).map_err(Error::Dma);
      let remapper = started?;

      active.insert(remapper)
    }
  };
  Ok(remapper)
}

pub(super) trait KeyboardController {
  fn open(
    &mut self,
    root: Option<acpi::Root>,
    machine: Machine,
  ) -> Result<Option<Keyboard>, Error>;

  fn close(&mut self, keyboard: Keyboard) -> Result<(), Error>;
}

pub(super) struct LocalKeyboardController;

impl LocalKeyboardController {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl KeyboardController for LocalKeyboardController {
  fn open(
    &mut self,
    root: Option<acpi::Root>,
    machine: Machine,
  ) -> Result<Option<Keyboard>, Error> {
    open_controller(root, machine)
  }

  fn close(&mut self, keyboard: Keyboard) -> Result<(), Error> {
    keyboard.close_controller()
  }
}

#[must_use = "run on the keyboard controller that owns the USB slot"]
pub(super) fn open<Controller: KeyboardController>(
  root: Option<acpi::Root>,
  machine: Machine,
) -> impl Effect<Option<Keyboard>, Error, Controller> {
  move |controller: &mut Controller| controller.open(root, machine)
}

fn open_controller(
  root: Option<acpi::Root>,
  machine: Machine,
) -> Result<Option<Keyboard>, Error> {
  let platform = Platform::new(root, machine)?;
  let scope = match platform {
    Platform::Remapped { .. } => Scope::Remapped,
    Platform::Virtual => Scope::Emulated,
    Platform::Unavailable => return Ok(None),
  };
  search_platform(platform, scope)
}

fn search_platform(mut platform: Platform, scope: Scope) -> Result<Option<Keyboard>, Error> {
  let discovered =
    LocalConfiguration::run(pci::controllers(scope)).map_err(|_excess| Error::TooManyControllers);
  let controllers = discovered?;

  let Ok(functions) = controllers.all();

  for pci in functions {
    let found = probe_controller(&mut platform, pci)?;

    match found {
      Some((controller, device, endpoint)) => {
        let mut keyboard = Keyboard {
          controller,
          platform,
          device,
          dci: endpoint.dci,
          pending: 0,
        };
        let Ok(()) = keyboard.request();
        return Ok(Some(keyboard));
      }
      None => {}
    }
  }

  Ok(None)
}

fn probe_controller(
  platform: &mut Platform,
  pci: Function,
) -> Result<Option<(Controller, Device, Endpoint)>, Error> {
  let coverage = platform.candidate(pci)?;

  match coverage {
    ivrs::Coverage::Assigned => open_assigned(platform, pci),
    ivrs::Coverage::Skipped => Ok(None),
  }
}

fn open_assigned(
  platform: &mut Platform,
  pci: Function,
) -> Result<Option<(Controller, Device, Endpoint)>, Error> {
  let controller = match Controller::open(pci, platform) {
    Ok(opened) => opened,
    Err(error) => {
      platform.revoke()?;
      return Err(error);
    }
  };
  inspect_keyboard(platform, controller)
}

fn inspect_keyboard(
  platform: &mut Platform,
  mut controller: Controller,
) -> Result<Option<(Controller, Device, Endpoint)>, Error> {
  match controller.keyboard() {
    Ok(Some((device, endpoint))) => Ok(Some((controller, device, endpoint))),
    Ok(None) => {
      release(controller, platform)?;
      Ok(None)
    }
    Err(error) => {
      release(controller, platform)?;
      Err(error)
    }
  }
}

fn release(controller: Controller, platform: &mut Platform) -> Result<(), Error> {
  let halted = controller.halt();
  drop(controller);
  let revoked = platform.revoke();
  let () = halted?;

  revoked
}

struct Geometry {
  base: u64,
  operational: u64,
  interrupter: u64,
  doorbells: u64,
  parameters: u32,
  ports: u8,
  scratchpads: u16,
}

impl Geometry {
  fn probe(pci: Function) -> Result<Self, Error> {
    let (address, length, slots, ports, parameters, scratchpads) = read_capabilities(pci)?;
    let Ok(doorbell_offset) =
      LocalControllerMemory::run(read32(address.within_limits_add(CAP_DBOFF)));
    let doorbells = u64::from(doorbell_offset & !3);
    let Ok(runtime_offset) =
      LocalControllerMemory::run(read32(address.within_limits_add(CAP_RTSOFF)));
    let runtime = u64::from(runtime_offset & !0x1f);
    let interrupter = runtime.within_limits_add(32);
    let registers_used = u64::from(length)
      .within_limits_add(0x400)
      .within_limits_add(u64::from(ports).within_limits_multiply(16));

    validate_topology((length, slots, ports), scratchpads)?;
    check_register_windows((registers_used, doorbells, interrupter))?;
    check_page_size(
      (address, length, ports),
      parameters,
      scratchpads,
      (doorbells, interrupter),
    )
  }
}

fn validate_topology(
  (length, slots, ports): (u8, u8, u8),
  scratchpads: u16,
) -> Result<(), Error> {
  match (length, slots, ports, scratchpads) {
    (0x20.., 1.., 1.., ..=480) => Ok(()),
    _ => Err(Error::Registers),
  }
}

fn read_capabilities(pci: Function) -> Result<(u64, u8, u8, u8, u32, u16), Error> {
  let Ok(assigned) = LocalConfiguration::run(pci.bar());
  let address = assigned.ok_or(Error::Registers)?;
  let Ok(()) = LocalConfiguration::run(pci.memory_space());
  let Ok(header) = LocalControllerMemory::run(read32(address.within_limits_add(CAP_CAPLENGTH)));
  let [length, _, _, _] = header.to_le_bytes();
  let Ok(topology) =
    LocalControllerMemory::run(read32(address.within_limits_add(CAP_HCSPARAMS1)));
  let [slots, _, _, ports] = topology.to_le_bytes();
  let Ok(parameters) =
    LocalControllerMemory::run(read32(address.within_limits_add(CAP_HCCPARAMS1)));
  let Ok(secondary) =
    LocalControllerMemory::run(read32(address.within_limits_add(CAP_HCSPARAMS2)));
  let count = (secondary.wrapping_shr(21) & 0x1f).wrapping_shl(5) | secondary.wrapping_shr(27);
  let scratch_count = u16::try_from(count).map_err(|_too_many| Error::Registers);
  let scratchpads = scratch_count?;
  Ok((address, length, slots, ports, parameters, scratchpads))
}

fn check_page_size(
  (address, length, ports): (u64, u8, u8),
  parameters: u32,
  scratchpads: u16,
  (doorbells, interrupter): (u64, u64),
) -> Result<Geometry, Error> {
  let operational = address.within_limits_add(u64::from(length));
  let Ok(page_sizes) =
    LocalControllerMemory::run(read32(operational.within_limits_add(OP_PAGESIZE)));

  match page_sizes & 1 {
    0 => return Err(Error::Registers),
    _ => {}
  }

  Ok(Geometry {
    base: address,
    operational,
    interrupter: address.within_limits_add(interrupter),
    doorbells: address.within_limits_add(doorbells),
    parameters,
    ports,
    scratchpads,
  })
}

impl Controller {
  fn keyboard(&mut self) -> Result<Option<(Device, Endpoint)>, Error> {
    for port in 1..=self.ports {
      let device = self.enumerate(port)?;

      match device {
        Some(keyboard) => return Ok(Some(keyboard)),
        None => {}
      }
    }

    Ok(None)
  }

  fn open(pci: Function, platform: &mut Platform) -> Result<Self, Error> {
    let properties = Geometry::probe(pci)?;
    reserve_controller(pci, platform, properties)
  }

  fn start(&self) -> Result<(), Error> {
    let command = self.operational.within_limits_add(OP_USBCMD);
    let status = self.operational.within_limits_add(OP_USBSTS);
    let ready = Condition {
      register: status,
      mask: USBSTS_CONTROLLER_NOT_READY,
      expected: 0,
    };
    let halted = Condition {
      register: status,
      mask: USBSTS_HALTED,
      expected: USBSTS_HALTED,
    };
    wait("controller ready", &[ready])?;
    let Ok(()) = LocalControllerMemory::run(write32(command, 0));
    wait("controller halt", &[halted])?;
    let Ok(()) = LocalControllerMemory::run(write32(command, USBCMD_RESET));
    let reset = Condition {
      register: command,
      mask: USBCMD_RESET,
      expected: 0,
    };
    wait("controller reset", &[reset, ready])?;

    let Ok(()) =
      LocalControllerMemory::run(write32(self.operational.within_limits_add(OP_CONFIG), 1));
    let Ok(()) =
      LocalControllerMemory::run(write32(self.operational.within_limits_add(OP_DNCTRL), 0));
    let Ok(contexts) = self.dma.at(Dma::CONTEXT_ADDRESSES);
    let Ok(()) = LocalControllerMemory::run(
      Quadword(self.operational.within_limits_add(OP_DCBAAP)).write(contexts.bus),
    );
    let Ok(()) = self.prepare_scratchpads();
    let Ok(command_head) = self.commands.dequeue();
    let Ok(()) = LocalControllerMemory::run(
      Quadword(self.operational.within_limits_add(OP_CRCR))
        .write(command_head | CRCR_RING_CYCLE_STATE),
    );
    let Ok(segment) = self.dma.at(Dma::SEGMENTS);
    let Ok(event_head) = self.events.dequeue();
    let Ok(()) = LocalControllerMemory::run(Quadword(segment.cpu).write(event_head));
    let Ok(()) =
      LocalControllerMemory::run(write32(segment.cpu.within_limits_add(8), RING_LENGTH));
    let Ok(()) =
      LocalControllerMemory::run(write32(self.interrupter.within_limits_add(IR_ERSTSZ), 1));
    let Ok(()) = LocalControllerMemory::run(
      Quadword(self.interrupter.within_limits_add(IR_ERDP)).write(event_head),
    );
    let Ok(()) = LocalConfiguration::run(self.pci.bus_master(Master::Enabled));
    let Ok(()) = LocalControllerMemory::run(
      Quadword(self.interrupter.within_limits_add(IR_ERSTBA)).write(segment.bus),
    );
    let Ok(()) = LocalControllerMemory::run(write32(
      self.interrupter.within_limits_add(IR_IMAN),
      IMAN_INTERRUPT_PENDING,
    ));
    let Ok(()) = LocalControllerMemory::run(write32(command, USBCMD_RUN));
    let running = Condition {
      register: status,
      mask: USBSTS_HALTED,
      expected: 0,
    };

    wait("controller start", &[running])
  }

  fn prepare_scratchpads(&self) -> Result<(), Never> {
    match self.scratchpads {
      0 => return Ok(()),
      _ => {}
    }

    let Ok(addresses) = self.dma.at(Dma::SCRATCH_ADDRESSES);
    let Ok(contexts) = self.dma.at(Dma::CONTEXT_ADDRESSES);
    let Ok(pages) = self.dma.at(FIXED_DMA_BYTES);

    for index in 0..self.scratchpads {
      let Ok(entry) = addresses.at(u64::from(index).within_limits_multiply(8));
      let address = pages
        .bus
        .within_limits_add(u64::from(index).within_limits_multiply(PAGE_BYTES));
      let Ok(()) = LocalControllerMemory::run(Quadword(entry.cpu).write(address));
    }

    LocalControllerMemory::run(Quadword(contexts.cpu).write(addresses.bus))
  }

  fn halt(&self) -> Result<(), Error> {
    let Ok(()) =
      LocalControllerMemory::run(write32(self.operational.within_limits_add(OP_USBCMD), 0));
    let halted = Condition {
      register: self.operational.within_limits_add(OP_USBSTS),
      mask: USBSTS_HALTED,
      expected: USBSTS_HALTED,
    };
    let stopped = wait("USB DMA stop", &[halted]);
    let Ok(()) = LocalConfiguration::run(self.pci.bus_master(Master::Disabled));

    stopped
  }

  fn ring_doorbell(&self, pipe: Pipe) -> Result<(), Never> {
    let address = self
      .doorbells
      .within_limits_add(u64::from(pipe.slot).within_limits_multiply(4));

    LocalControllerMemory::run(write32(address, u32::from(pipe.endpoint)))
  }

  fn next_event(&mut self) -> Result<Option<Trb>, Error> {
    let Ok(status) =
      LocalControllerMemory::run(read32(self.operational.within_limits_add(OP_USBSTS)));

    match status & (USBSTS_HOST_SYSTEM_ERROR | USBSTS_HOST_CONTROLLER_ERROR) {
      0 => {}
      _ => return Err(Error::Controller),
    }

    let Ok(event) = LocalControllerMemory::run(self.events.pop());

    Ok(match event {
      Some(completed) => {
        let Ok(head) = self.events.dequeue();
        let Ok(()) = LocalControllerMemory::run(
          Quadword(self.interrupter.within_limits_add(IR_ERDP))
            .write(head | ERDP_EVENT_HANDLER_BUSY),
        );
        let Ok(()) = LocalControllerMemory::run(write32(
          self.interrupter.within_limits_add(IR_IMAN),
          IMAN_INTERRUPT_PENDING,
        ));

        Some(completed)
      }
      None => None,
    })
  }

  fn command(
    &mut self,
    name: &'static str,
    kind: u32,
    slot: u8,
    context: u64,
  ) -> Result<u8, Error> {
    let Ok(command) = trb_type_field(kind);
    let Ok(target) = trb_slot_field(slot);
    let Ok([address]) = LocalControllerMemory::run(self.commands.append([Trb {
      parameter: context,
      status: 0,
      control: command | target,
    }]));
    let Ok(()) = self.ring_doorbell(Pipe {
      slot: 0,
      endpoint: 0,
    });
    let Ok(started) = LocalControllerMemory::run(cycle_count());

    for _poll in 0..TIMEOUT_CYCLES {
      let completion = self.poll_command(name, address)?;

      match completion {
        Some(assigned) => return Ok(assigned),
        None => {}
      }

      poll_deadline(started, name)?;
    }

    Err(Error::Timeout(name))
  }

  fn poll_command(&mut self, name: &'static str, address: u64) -> Result<Option<u8>, Error> {
    let next = self.next_event()?;
    let completion = command_completion(next, address, name)?;
    Ok(completion)
  }

  fn request(&mut self, device: Device, request: [u8; 8]) -> Result<u32, Error> {
    let [_, _, _, _, _, _, low, high] = request;
    let length = u32::from(u16::from_le_bytes([low, high]));
    let pipe = Pipe {
      slot: device.slot,
      endpoint: 1,
    };
    let Ok(transfer) = self.control_transfer(request, length);
    let Ok(()) = self.ring_doorbell(pipe);

    self.await_control(pipe, transfer)
  }

  fn control_transfer(
    &mut self,
    request: [u8; 8],
    length: u32,
  ) -> Result<ControlTransfer, Never> {
    let Ok(setup_stage) = trb_type_field(TRB_SETUP_STAGE);
    let Ok(status_stage) = trb_type_field(TRB_STATUS_STAGE);
    let transfer_type = match length {
      0 => TRT_NO_DATA,
      _ => TRT_IN_DATA,
    };
    let setup = Trb {
      parameter: u64::from_le_bytes(request),
      status: 8,
      control: setup_stage | TRB_IDT | transfer_type.wrapping_shl(16),
    };

    Ok(match length {
      0 => {
        let status = Trb {
          parameter: 0,
          status: 0,
          control: status_stage | TRB_IOC | TRB_DIR_IN,
        };
        let Ok([_, last]) = LocalControllerMemory::run(self.control.append([setup, status]));

        ControlTransfer {
          data: None,
          last,
          length,
        }
      }
      _ => {
        let Ok(buffer) = self.dma.at(Dma::BUFFER);
        let Ok(data_stage) = trb_type_field(TRB_DATA_STAGE);
        let data = Trb {
          parameter: buffer.bus,
          status: length,
          control: data_stage | TRB_DIR_IN | TRB_ISP,
        };
        let status = Trb {
          parameter: 0,
          status: 0,
          control: status_stage | TRB_IOC,
        };
        let Ok([_, data_address, last]) =
          LocalControllerMemory::run(self.control.append([setup, data, status]));

        ControlTransfer {
          data: Some(data_address),
          last,
          length,
        }
      }
    })
  }

  fn await_control(&mut self, pipe: Pipe, transfer: ControlTransfer) -> Result<u32, Error> {
    let Ok(started) = LocalControllerMemory::run(cycle_count());
    let mut transferred = transfer.length;

    for _poll in 0..TIMEOUT_CYCLES {
      let progress = self.poll_until_deadline(pipe, &transfer, started)?;

      match progress {
        ControlProgress::Waiting => {}
        ControlProgress::Short(residual) => {
          transferred = transferred.within_limits_subtract(residual)
        }
        ControlProgress::Complete => return Ok(transferred),
      }
    }

    Err(Error::Timeout("control transfer"))
  }

  fn poll_until_deadline(
    &mut self,
    pipe: Pipe,
    transfer: &ControlTransfer,
    started: u64,
  ) -> Result<ControlProgress, Error> {
    let progress = self.poll_control(pipe, transfer)?;

    match progress {
      ControlProgress::Complete => {}
      ControlProgress::Waiting | ControlProgress::Short(_) => {
        poll_deadline(started, "control transfer")?
      }
    }

    Ok(progress)
  }

  fn poll_control(
    &mut self,
    pipe: Pipe,
    transfer: &ControlTransfer,
  ) -> Result<ControlProgress, Error> {
    let next = self.next_event()?;
    let progress = transfer.observe(pipe, next)?;
    Ok(progress)
  }

  fn port(&self, port: u8) -> Result<u64, Never> {
    let offset =
      u64::from(port.within_limits_subtract(1)).within_limits_multiply(OP_PORT_REG_SIZE);

    Ok(
      self
        .operational
        .within_limits_add(OP_PORTSC_BASE)
        .within_limits_add(offset),
    )
  }

  fn enumerate(&mut self, port: u8) -> Result<Option<(Device, Endpoint)>, Error> {
    let resumed = self.reset_port(port)?;
    self.enumerate_port(port, resumed)
  }

  fn enumerate_port(
    &mut self,
    port: u8,
    resumed: Option<u8>,
  ) -> Result<Option<(Device, Endpoint)>, Error> {
    let speed = match resumed {
      Some(speed) => speed,
      None => return Ok(None),
    };
    let packet = match speed {
      1 | 2 => 8,
      3 => 64,
      _ => return Ok(None),
    };
    self.enumerate_slot((port, speed), packet)
  }

  fn enumerate_slot(
    &mut self,
    (port, speed): (u8, u8),
    packet: u16,
  ) -> Result<Option<(Device, Endpoint)>, Error> {
    let slot = self.command("enable slot", TRB_ENABLE_SLOT, 0, 0)?;

    match slot {
      1 => {}
      _ => return Err(Error::Controller),
    }

    let device = Device { port, speed, slot };
    self.address_device(device, packet)?;
    self.configure_slot(slot, device)
  }

  fn configure_slot(
    &mut self,
    slot: u8,
    device: Device,
  ) -> Result<Option<(Device, Endpoint)>, Error> {
    let selected = self.keyboard_endpoint(device)?;
    let endpoint = match selected {
      Some(endpoint) => endpoint,
      None => {
        let _disabled = self.command("disable slot", TRB_DISABLE_SLOT, slot, 0)?;

        return Ok(None);
      }
    };
    self.configure_keyboard(device, endpoint)?;

    Ok(Some((device, endpoint)))
  }

  #[doc = "Clear the initial connection event latched by reset before addressing the device. Subsequent changes indicate hotplug."]
  fn reset_port(&self, port: u8) -> Result<Option<u8>, Error> {
    let Ok(reg) = self.port(port);
    let Ok(before) = LocalControllerMemory::run(read32(reg));
    let Ok(speed) = port_speed(before);

    match (before & PORTSC_CONNECTED, speed) {
      (0, _) | (_, 4..) => return Ok(None),
      (_, 0..=3) => {}
    }

    let Ok(()) = LocalControllerMemory::run(write32(
      reg,
      (before & !PORT_WRITE_ACTIONS) | PORTSC_POWER | PORTSC_RESET | PORTSC_CONNECTION_CHANGED,
    ));
    let reset = Condition {
      register: reg,
      mask: PORTSC_RESET,
      expected: 0,
    };
    wait("USB root port reset", &[reset])?;
    let Ok(after) = LocalControllerMemory::run(read32(reg));
    let Ok(()) = LocalControllerMemory::run(write32(
      reg,
      (after & !PORT_WRITE_ACTIONS) | PORTSC_CONNECTION_CHANGED,
    ));
    let Ok(reported_speed) = port_speed(after);
    let connected = PORTSC_CONNECTED | PORTSC_ENABLED;

    Ok(match Equality::from(after & connected == connected) {
      Equality::Equal => Some(reported_speed),
      Equality::Unequal => None,
    })
  }

  fn address_device(&mut self, device: Device, packet: u16) -> Result<(), Error> {
    let Ok(output) = self.dma.at(Dma::DEVICE_CONTEXT);
    let Ok(input) = self.dma.at(Dma::INPUT_CONTEXT);
    let Ok(ring) = self.dma.at(Dma::CONTROL_TRANSFER);
    let Ok(()) = clear_page(output.cpu);
    let Ok(()) = clear_page(ring.cpu);
    let Ok(control) = Ring::new(ring);
    self.control = control;
    let Ok(contexts) = self.dma.at(Dma::CONTEXT_ADDRESSES);
    let Ok(device_context) = contexts.at(u64::from(device.slot).within_limits_multiply(8));
    let Ok(()) = LocalControllerMemory::run(Quadword(device_context.cpu).write(output.bus));
    let Ok(()) = self.slot_context(
      device,
      SlotContext {
        last_endpoint: 1,
        updates: 0b11,
      },
    );
    let endpoint_offset = self.context_size.within_limits_multiply(2);
    let Ok(()) = self.endpoint_context(EndpointContext {
      offset: endpoint_offset,
      kind: EndpointKind::Control,
      packet,
      interval: 0,
      dequeue: ring.bus,
    });
    let _addressed =
      self.command("address device", TRB_ADDRESS_DEVICE, device.slot, input.bus)?;

    let mut descriptor = [0; 8];
    self.descriptor(device, 1, &mut descriptor)?;
    let [_, _, _, _, _, _, _, reported] = descriptor;
    let actual = u16::from(reported);

    self.prepare_address(device, (packet, input, endpoint_offset, actual))
  }

  fn prepare_address(
    &mut self,
    device: Device,
    (packet, input, endpoint_offset, actual): (u16, Mapping, u64, u16),
  ) -> Result<(), Error> {
    match actual {
      8 | 16 | 32 | 64 => {}
      _ => return Err(Error::Descriptor),
    }

    match Equality::from(actual == packet) {
      Equality::Equal => Ok(()),
      Equality::Unequal => {
        let Ok(()) = clear_page(input.cpu);
        let Ok(()) = LocalControllerMemory::run(write32(
          input.cpu.within_limits_add(4),
          1_u32.wrapping_shl(1),
        ));
        let at = input
          .cpu
          .within_limits_add(endpoint_offset)
          .within_limits_add(4);
        let Ok(()) = LocalControllerMemory::run(write32(at, u32::from(actual).wrapping_shl(16)));
        let _evaluated = self.command(
          "update control packet size",
          TRB_EVALUATE_CONTEXT,
          device.slot,
          input.bus,
        )?;

        Ok(())
      }
    }
  }

  fn keyboard_endpoint(&mut self, device: Device) -> Result<Option<Endpoint>, Error> {
    let mut config = [0; 512];
    let header = config.first_chunk_mut::<9>().ok_or(Error::Descriptor)?;
    self.descriptor(device, 2, header)?;
    let [_, _, low, high, ..] = *header;
    let size = u16::from_le_bytes([low, high]);

    self.parse_endpoint(device, config, size)
  }

  fn parse_endpoint(
    &mut self,
    device: Device,
    mut config: [u8; 512],
    size: u16,
  ) -> Result<Option<Endpoint>, Error> {
    match size {
      9.. => {}
      _ => return Err(Error::Descriptor),
    }

    let Ok(end) = console_core_number_conversion::index(size);
    let data = config.get_mut(..end).ok_or(Error::Descriptor)?;
    self.descriptor(device, 2, data)?;
    self.classify_endpoint(device, data)
  }

  fn classify_endpoint(
    &mut self,
    device: Device,
    data: &[u8],
  ) -> Result<Option<Endpoint>, Error> {
    match self.protocol {
      Protocol::Tablet => self.tablet_endpoint(device, data),
      Protocol::Keys => {
        let Ok(endpoint) = Endpoint::from_configuration(data);
        Ok(endpoint)
      }
    }
  }

  fn configure_keyboard(&mut self, device: Device, endpoint: Endpoint) -> Result<(), Error> {
    let Ok(input) = self.dma.at(Dma::INPUT_CONTEXT);
    let context_at = self
      .context_size
      .within_limits_multiply(u64::from(endpoint.dci).within_limits_add(1));
    let Ok(()) = self.slot_context(
      device,
      SlotContext {
        last_endpoint: endpoint.dci,
        updates: 1 | 1_u32.wrapping_shl(u32::from(endpoint.dci)),
      },
    );
    let interval = match device.speed {
      3 => endpoint.interval.clamp(1, 16).within_limits_subtract(1),
      _ => {
        let value = u32::from(endpoint.interval.max(1))
          .within_limits_multiply(8)
          .ilog2()
          .min(10);
        let [first, _, _, _] = value.to_le_bytes();

        first
      }
    };
    let Ok(head) = self.reports.dequeue();
    let Ok(()) = self.endpoint_context(EndpointContext {
      offset: context_at,
      kind: EndpointKind::InterruptIn,
      packet: endpoint.max_packet,
      interval,
      dequeue: head,
    });
    let _configured = self.command(
      "configure keyboard endpoint",
      TRB_CONFIGURE_ENDPOINT,
      device.slot,
      input.bus,
    )?;
    self.select_input(device, endpoint)
  }

  fn select_input(&mut self, device: Device, endpoint: Endpoint) -> Result<(), Error> {
    let _selected = self.request(device, [0, 9, endpoint.configuration, 0, 0, 0, 0, 0])?;

    match self.protocol {
      Protocol::Keys => {
        let _boot_protocol =
          self.request(device, [0x21, 0x0b, 0, 0, endpoint.interface, 0, 0, 0])?;
      }
      Protocol::Tablet => {}
    }

    Ok(())
  }

  fn descriptor(&mut self, device: Device, kind: u8, dest: &mut [u8]) -> Result<(), Error> {
    let size = u16::try_from(dest.len()).map_err(|_wide| Error::Descriptor)?;
    let [low, high] = size.to_le_bytes();
    let received = self.request(device, [0x80, 6, 0, kind, 0, 0, low, high])?;

    match Equality::from(received == u32::from(size)) {
      Equality::Equal => {}
      Equality::Unequal => return Err(Error::Descriptor),
    }

    let Ok(buffer) = self.dma.at(Dma::BUFFER);
    let Ok(()) = LocalControllerMemory::run(copy_buffer(buffer.cpu, dest));

    Ok(())
  }

  fn slot_context(&self, device: Device, context: SlotContext) -> Result<(), Never> {
    let Ok(input) = self.dma.at(Dma::INPUT_CONTEXT);
    let Ok(()) = clear_page(input.cpu);
    let Ok(()) =
      LocalControllerMemory::run(write32(input.cpu.within_limits_add(4), context.updates));
    let slot = input.cpu.within_limits_add(self.context_size);
    let speed = u32::from(device.speed).wrapping_shl(20);
    let entries = u32::from(context.last_endpoint).wrapping_shl(27);
    let Ok(()) = LocalControllerMemory::run(write32(slot, speed | entries));

    LocalControllerMemory::run(write32(
      slot.within_limits_add(4),
      u32::from(device.port).wrapping_shl(16),
    ))
  }

  fn endpoint_context(&self, endpoint: EndpointContext) -> Result<(), Never> {
    let Ok(context) = self.dma.at(Dma::INPUT_CONTEXT);
    let at = context.cpu.within_limits_add(endpoint.offset);
    let packet = u32::from(endpoint.packet);
    let (kind, transfer) = match endpoint.kind {
      EndpointKind::Control => (EP_TYPE_CONTROL, 8),
      #[cfg(feature = "installed-generation")]
      EndpointKind::BulkIn => (6, packet),
      #[cfg(feature = "installed-generation")]
      EndpointKind::BulkOut => (2, packet),
      EndpointKind::InterruptIn => (EP_TYPE_INTERRUPT_IN, packet | packet.wrapping_shl(16)),
    };
    let Ok(()) =
      LocalControllerMemory::run(write32(at, u32::from(endpoint.interval).wrapping_shl(16)));
    let Ok(()) = LocalControllerMemory::run(write32(
      at.within_limits_add(4),
      packet.wrapping_shl(16) | kind.wrapping_shl(3) | 3_u32.wrapping_shl(1),
    ));
    let Ok(()) =
      LocalControllerMemory::run(Quadword(at.within_limits_add(8)).write(endpoint.dequeue | 1));

    LocalControllerMemory::run(write32(at.within_limits_add(16), transfer))
  }
}

fn reserve_controller(
  pci: Function,
  platform: &mut Platform,
  properties: Geometry,
) -> Result<Controller, Error> {
  let ownership = legacy::Capabilities {
    base: properties.base,
    parameters: properties.parameters,
  };
  let () = LocalControllerMemory::run(ownership.claim())?;
  let Ok(()) = LocalConfiguration::run(pci.bus_master(Master::Disabled));
  let bytes = FIXED_DMA_BYTES
    .within_limits_add(u64::from(properties.scratchpads).within_limits_multiply(4096));
  let memory = amd_vi::reserve(bytes).map_err(Error::Dma);
  let physical = memory?;
  let dma = platform.map(
    pci,
    PhysicalPages {
      base: physical,
      bytes,
    },
  )?;

  let dma_end = dma.bus.within_limits_add(bytes.within_limits_subtract(1));

  match (properties.parameters & 1, dma_end.cmp(&u64::from(u32::MAX))) {
    (0, core::cmp::Ordering::Greater) => return Err(Error::Allocation),
    _addressable => {}
  }

  build_controller(pci, properties, dma)
}

fn build_controller(
  pci: Function,
  properties: Geometry,
  dma: Mapping,
) -> Result<Controller, Error> {
  let context_size = match properties.parameters & 4 {
    0 => 32,
    _ => 64,
  };
  let Ok(command_region) = dma.at(Dma::COMMANDS);
  let Ok(event_region) = dma.at(Dma::EVENTS);
  let Ok(control_region) = dma.at(Dma::CONTROL_TRANSFER);
  let Ok(report_region) = dma.at(Dma::REPORTS);
  let Ok(commands) = Ring::new(command_region);
  let Ok(events) = Ring::new(event_region);
  let Ok(control) = Ring::new(control_region);
  let Ok(reports) = Ring::new(report_region);
  let controller = Controller {
    protocol: Protocol::Keys,
    pci,
    operational: properties.operational,
    interrupter: properties.interrupter,
    doorbells: properties.doorbells,
    ports: properties.ports,
    context_size,
    dma,
    scratchpads: properties.scratchpads,
    commands,
    events,
    control,
    reports,
  };

  match controller.start() {
    Ok(()) => Ok(controller),
    Err(error) => {
      let Ok(()) = LocalConfiguration::run(pci.bus_master(Master::Disabled));

      Err(error)
    }
  }
}

struct SlotContext {
  last_endpoint: u8,
  updates: u32,
}

enum EndpointKind {
  #[cfg(feature = "installed-generation")]
  BulkIn,
  #[cfg(feature = "installed-generation")]
  BulkOut,
  Control,
  InterruptIn,
}

struct EndpointContext {
  offset: u64,
  kind: EndpointKind,
  packet: u16,
  interval: u8,
  dequeue: u64,
}

struct ControlTransfer {
  data: Option<u64>,
  last: u64,
  length: u32,
}

enum ControlProgress {
  Waiting,
  Short(u32),
  Complete,
}

impl ControlTransfer {
  fn observe(&self, pipe: Pipe, next: Option<Trb>) -> Result<ControlProgress, Error> {
    let event = match next {
      Some(event) => event,
      None => return Ok(ControlProgress::Waiting),
    };
    let Ok(relation) = pipe.accepts(event);

    match relation {
      Relation::Same => {}
      Relation::Other => return Ok(ControlProgress::Waiting),
    }

    self.check_transfer_completion(event)
  }

  fn check_transfer_completion(&self, event: Trb) -> Result<ControlProgress, Error> {
    let Ok(code) = trb_completion_of(event.status);

    match (
      code,
      self.data == Some(event.parameter),
      event.parameter == self.last,
    ) {
      (COMP_SHORT_PACKET, true, _) => {
        let Ok(residual) = trb_residual_of(event.status);

        Ok(ControlProgress::Short(residual))
      }
      (COMP_SUCCESS, _, true) => Ok(ControlProgress::Complete),
      (COMP_SUCCESS, _, false) => Ok(ControlProgress::Waiting),
      (error, _, _) => Err(Error::Completion("control transfer", error)),
    }
  }
}

fn command_completion(
  next: Option<Trb>,
  address: u64,
  name: &'static str,
) -> Result<Option<u8>, Error> {
  let event = match next {
    Some(event) => event,
    None => return Ok(None),
  };
  let Ok(kind) = trb_type_of(event.control);

  match (kind, event.parameter.cmp(&address)) {
    (TRB_COMMAND_COMPLETION, core::cmp::Ordering::Equal) => {}
    _unrelated => return Ok(None),
  }

  check_command_completion(name, event)
}

fn check_command_completion(name: &'static str, event: Trb) -> Result<Option<u8>, Error> {
  let Ok(code) = trb_completion_of(event.status);
  let Ok(assigned) = trb_slot_of(event.control);

  match code {
    COMP_SUCCESS => Ok(Some(assigned)),
    other => Err(Error::Completion(name, other)),
  }
}

#[derive(Clone, Copy)]
struct Pipe {
  slot: u8,
  endpoint: u8,
}

enum Relation {
  Same,
  Other,
}

impl Pipe {
  fn accepts(self, event: Trb) -> Result<Relation, Never> {
    let Ok(kind) = trb_type_of(event.control);
    let Ok(slot) = trb_slot_of(event.control);
    let Ok(endpoint) = trb_endpoint_of(event.control);

    Ok(
      match (kind, (slot, endpoint).cmp(&(self.slot, self.endpoint))) {
        (TRB_TRANSFER_EVENT, core::cmp::Ordering::Equal) => Relation::Same,
        _unrelated => Relation::Other,
      },
    )
  }
}

impl Drop for Controller {
  fn drop(&mut self) {
    let Ok(()) =
      LocalControllerMemory::run(write32(self.operational.within_limits_add(OP_USBCMD), 0));
    let Ok(()) = LocalConfiguration::run(self.pci.bus_master(Master::Disabled));
  }
}

pub(super) enum DmaMode {
  AmdVi,
  Direct,
}

impl Keyboard {
  pub(super) fn dma_mode(&self) -> Result<DmaMode, Never> {
    Ok(match self.platform {
      Platform::Remapped { .. } => DmaMode::AmdVi,
      Platform::Virtual | Platform::Unavailable => DmaMode::Direct,
    })
  }

  #[must_use = "run on the keyboard controller that owns the USB slot"]
  pub(super) fn close<Controller: KeyboardController>(
    self,
  ) -> impl Effect<(), Error, Controller> {
    move |controller: &mut Controller| controller.close(self)
  }

  fn close_controller(self) -> Result<(), Error> {
    let Self {
      controller,
      mut platform,
      ..
    } = self;

    release(controller, &mut platform)
  }

  fn request(&mut self) -> Result<(), Never> {
    let Ok(buffer) = self.controller.dma.at(Dma::BUFFER);
    let Ok(normal) = trb_type_field(TRB_NORMAL);
    let Ok([address]) = LocalControllerMemory::run(self.controller.reports.append([Trb {
      parameter: buffer.bus,
      status: BootReport::BYTES,
      control: normal | TRB_IOC | TRB_ISP,
    }]));
    self.pending = address;

    self.controller.ring_doorbell(Pipe {
      slot: self.device.slot,
      endpoint: self.dci,
    })
  }

  #[must_use = "run on the keyboard controller that owns the USB slot"]
  pub(super) fn poll() -> impl Effect<Option<[u8; BootReport::LENGTH]>, Error, Self> {
    Self::poll_report
  }

  fn poll_report(&mut self) -> Result<Option<[u8; BootReport::LENGTH]>, Error> {
    let Ok(port) = self.controller.port(self.device.port);
    let Ok(state) = LocalControllerMemory::run(read32(port));

    match state & (PORTSC_CONNECTED | PORTSC_CONNECTION_CHANGED) {
      PORTSC_CONNECTED => {}
      _ => return Err(Error::Disconnected),
    }

    let pipe = Pipe {
      slot: self.device.slot,
      endpoint: self.dci,
    };

    self.queued_report(pipe)
  }

  #[doc = "Disable Slot fences transfers from the old device. Reuse its addresses only after consuming the completion in order."]
  #[must_use = "run on the keyboard controller that owns the USB slot"]
  pub(super) fn retire() -> impl Effect<(), Error, Self> {
    |keyboard: &mut Self| {
      let _slot = keyboard.controller.command(
        "retire keyboard",
        TRB_DISABLE_SLOT,
        keyboard.device.slot,
        0,
      )?;
      keyboard.pending = 0;
      let Ok(mapping) = keyboard.controller.dma.at(Dma::REPORTS);
      let Ok(()) = clear_page(mapping.cpu);
      let Ok(ring) = Ring::new(mapping);
      keyboard.controller.reports = ring;
      let Ok(buffer) = keyboard.controller.dma.at(Dma::BUFFER);
      let Ok(()) = clear_page(buffer.cpu);
      Ok(())
    }
  }

  #[must_use = "run on the keyboard controller that owns the USB slot"]
  pub(super) fn reconnect() -> impl Effect<Option<()>, Error, Self> {
    |keyboard: &mut Self| {
      for port in 1..=keyboard.controller.ports {
        let found = keyboard.changed_port(port)?;
        let (device, endpoint) = match found {
          Some(connection) => connection,
          None => continue,
        };
        keyboard.device = device;
        keyboard.dci = endpoint.dci;
        let Ok(()) = keyboard.request();
        return Ok(Some(()));
      }

      Ok(None)
    }
  }

  fn changed_port(&mut self, port: u8) -> Result<Option<(Device, Endpoint)>, Error> {
    let Ok(register) = self.controller.port(port);
    let Ok(status) = LocalControllerMemory::run(read32(register));

    match status & PORTSC_CONNECTION_CHANGED {
      0 => return Ok(None),
      _ => {}
    }

    let Ok(()) = LocalControllerMemory::run(write32(
      register,
      (status & !PORT_WRITE_ACTIONS) | PORTSC_CONNECTION_CHANGED,
    ));
    self.controller.enumerate(port)
  }

  fn queued_report(&mut self, pipe: Pipe) -> Result<Option<[u8; BootReport::LENGTH]>, Error> {
    for _event in 0..RING_LENGTH {
      let next = self.report_event(pipe)?;

      match next {
        ReportEvent::Empty => return Ok(None),
        ReportEvent::Skip => continue,
        ReportEvent::Current(event) => return self.receive_report(event),
      }
    }

    Ok(None)
  }

  fn report_event(&mut self, pipe: Pipe) -> Result<ReportEvent, Error> {
    let queued = self.controller.next_event()?;
    let event = match queued {
      Some(found) => found,
      None => return Ok(ReportEvent::Empty),
    };
    let Ok(relation) = pipe.accepts(event);
    Ok(match (relation, event.parameter == self.pending) {
      (Relation::Same, true) => ReportEvent::Current(event),
      (Relation::Other, _) | (Relation::Same, false) => ReportEvent::Skip,
    })
  }

  fn receive_report(&mut self, event: Trb) -> Result<Option<[u8; BootReport::LENGTH]>, Error> {
    let Ok(code) = trb_completion_of(event.status);

    match code {
      COMP_SUCCESS | COMP_SHORT_PACKET => {}
      error => return Err(Error::Completion("keyboard report", error)),
    }

    let Ok(residual) = trb_residual_of(event.status);
    let report = self.decode_report(residual)?;
    let Ok(()) = self.request();
    Ok(report)
  }

  fn decode_report(&self, residual: u32) -> Result<Option<[u8; BootReport::LENGTH]>, Error> {
    let report = match (self.controller.protocol, residual) {
      (Protocol::Keys, 0) => {
        let mut report = [0; BootReport::LENGTH];
        let Ok(buffer) = self.controller.dma.at(Dma::BUFFER);
        let Ok(()) = LocalControllerMemory::run(copy_buffer(buffer.cpu, &mut report));

        Some(report)
      }
      (Protocol::Tablet, 2) => {
        let mut report = [0; BootReport::LENGTH];
        let Ok(buffer) = self.controller.dma.at(Dma::BUFFER);
        let sample = report.first_chunk_mut::<6>().ok_or(Error::Descriptor)?;
        let Ok(()) = LocalControllerMemory::run(copy_buffer(buffer.cpu, sample));
        Some(report)
      }
      _ => None,
    };

    Ok(report)
  }
}

enum ReportEvent {
  Empty,
  Skip,
  Current(Trb),
}

fn port_speed(value: u32) -> Result<u8, Never> {
  let [speed, ..] = (value.wrapping_shr(PORTSC_SPEED_SHIFT) & PORTSC_SPEED_MASK).to_le_bytes();

  Ok(speed)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "clearing an inactive DMA page requires writing its owned raw memory"
  )
)]
fn clear_page(address: u64) -> Result<(), Never> {
  let Ok(pointer) = console_core_number_conversion::index(address);

  // SAFETY: only unused or disabled device pages and the input context
  // after command completion are cleared. Each region is a full DMA page.
  // SAFETY REVIEW: owner=xHCI driver | bounds=one 4096-byte DMA page | lifetime=before reuse of inactive page | synchronization=device disabled or previous command completed
  unsafe { ptr::with_exposed_provenance_mut::<u8>(pointer).write_bytes(0, 4096) };

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "copying a completed DMA report uses volatile reads from the controller's owned window"
  )
)]
fn copy_buffer_locally(address: u64, dest: &mut [u8]) -> Result<(), Never> {
  for (byte_address, out) in (address..).zip(dest) {
    let Ok(at) = console_core_number_conversion::index(byte_address);
    // SAFETY: completion was acquired from the event ring before this read.
    // The buffer has a whole page and the caller requests at most 512 bytes.
    // SAFETY REVIEW: owner=xHCI transfer driver | bounds=one byte in a response of at most 512 bytes | lifetime=until buffer is posted again | synchronization=volatile read after acquiring completion
    *out = unsafe { ptr::with_exposed_provenance::<u8>(at).read_volatile() };
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the TSC instruction supplies a deadline on this boot CPU"
  )
)]
fn timestamp_locally() -> Result<u64, Never> {
  // SAFETY: all polling runs on the boot CPU and the x86-64 target has a TSC.
  // SAFETY REVIEW: owner=boot processor | bounds=one TSC sample | lifetime=current controller wait | synchronization=local read on polling CPU
  Ok(unsafe { _rdtsc() })
}

#[derive(Clone, Copy)]
struct Condition {
  register: u64,
  mask: u32,
  expected: u32,
}

fn wait(stage: &'static str, conditions: &[Condition]) -> Result<(), Error> {
  let Ok(started) = LocalControllerMemory::run(cycle_count());

  for _poll in 0..TIMEOUT_CYCLES {
    let ready = conditions.iter().all(|wanted| {
      let Ok(value) = LocalControllerMemory::run(read32(wanted.register));

      value & wanted.mask == wanted.expected
    });

    match Equality::from(ready) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let Ok(now) = LocalControllerMemory::run(cycle_count());

    match now.wrapping_sub(started).cmp(&TIMEOUT_CYCLES) {
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => break,
      core::cmp::Ordering::Less => core::hint::spin_loop(),
    }
  }

  Err(Error::Timeout(stage))
}

fn check_register_windows(
  (registers_used, doorbells, interrupter): (u64, u64, u64),
) -> Result<(), Error> {
  let ends = [
    registers_used,
    doorbells.within_limits_add(8),
    interrupter.within_limits_add(32),
  ];
  ends
    .into_iter()
    .all(|end| end <= BAR_BYTES)
    .then_some(())
    .ok_or(Error::Registers)
}

fn poll_deadline(started: u64, name: &'static str) -> Result<(), Error> {
  let Ok(now) = LocalControllerMemory::run(cycle_count());
  (now.wrapping_sub(started) < TIMEOUT_CYCLES)
    .then_some(())
    .ok_or(Error::Timeout(name))?;
  core::hint::spin_loop();
  Ok(())
}
