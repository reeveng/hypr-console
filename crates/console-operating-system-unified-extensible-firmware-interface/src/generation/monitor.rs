//! Optional, preallocated Bochs display on the only hotplug bridge of
//! the Q35 fixture. The display never receives bus-master authority.
use super::{Action, Never, Session, SessionFiles, line, power::Power};
use crate::{
  display::{self, FirmwareDisplay},
  pci::{self, Function, LocalConfiguration, Scope},
  virtio::{Dma, LocalDeviceAccess, Ports, Register},
};
use console_core_computer_concepts::Equality;
use console_core_iteration::Emptiness;
use console_operating_system_consoleos::display::{FramebufferRegion, Panel, Pixels, Screen};

mod connection;
mod viewer;
use console_program_contract::services::desktop::viewer_input::{
  ACCEPT, Page, REQUEST, VERSION, Word,
};

struct Header<'a>(&'a mut Dma);

impl Page for Header<'_> {
  type Error = Never;

  fn load(&mut self, word: Word) -> Result<u32, Never> {
    let Ok(at) = word.offset();
    LocalDeviceAccess::run(self.0.read(at))
  }

  fn store(&mut self, word: Word, value: u32) -> Result<(), Never> {
    let Ok(at) = word.offset();
    LocalDeviceAccess::run(self.0.write(at, value))
  }
}

use connection::{Change, Connection, Displays, Position, Request};
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::display::ScreenError;

pub(super) struct Output(Connection<Screen<'static>>);

#[doc = "QEMU ICH9 hotplug bridge zero owns the sole downstream slot 01:00.0."]
const HOTPLUG: Ports = Ports(0xcc0);

struct Bridge;

impl Displays<Screen<'static>> for Bridge {
  type Fault = ScreenError;

  fn exchange(&mut self, spare: &mut Screen<'static>) -> Result<(), ScreenError> {
    FirmwareDisplay::run(display::exchange(spare))
  }

  fn requests(&mut self) -> Result<u32, Never> {
    let Ok(()) = LocalDeviceAccess::run(HOTPLUG.write(Register::SELECT_BRIDGE, 0));
    LocalDeviceAccess::run(HOTPLUG.read(Register::EJECT_REQUEST))
  }

  fn eject(&mut self) -> Result<(), Never> {
    LocalDeviceAccess::run(HOTPLUG.write(Register::EJECT_SLOT, 1))
  }
}

impl Output {
  pub(super) fn outputs(
    &self,
  ) -> Result<console_operating_system_consoleos::login::desktop::Outputs, Never> {
    use console_operating_system_consoleos::login::desktop::Outputs;
    Ok(match &self.0 {
      Connection::Alone => Outputs::Internal,
      Connection::Paired {
        active: Position::Internal,
        ..
      } => Outputs::PairedInternalActive,
      Connection::Paired {
        active: Position::External,
        ..
      } => Outputs::PairedExternalActive,
    })
  }

  pub(super) fn discover(power: &Power) -> Result<Self, Never> {
    let connection = match power {
      Power::Unavailable | Power::Suspended => Connection::Alone,
      Power::Awake => match connect() {
        Ok(spare) => Connection::Paired {
          spare,
          active: Position::Internal,
        },
        Err(_unsupported_display) => Connection::Alone,
      },
    };

    Ok(Self(connection))
  }

  pub(super) fn home(&mut self) -> Result<(), Never> {
    let Ok(_change) = self.0.handle(Request::Home).run(&mut Bridge);
    Ok(())
  }
}

enum Unsupported {
  Topology,
  Mapping,
  Controller,
  Framebuffer,
}

#[doc = "One x86-64 writer holds the sequence odd during volatile pixel writes."]
#[doc = "Readers require the same even sequence before and after each copy, including at wraparound."]
pub(super) struct Viewer {
  header: Dma,
  sequence: u32,
  input: Option<viewer::Input>,
  seat_epoch: u32,
}

#[cfg_attr(
  dylint_lib = "explicit115_no_lossy_accounting",
  expect(
    explicit115_no_lossy_accounting,
    reason = "The shared display protocol compares 32-bit change markers for equality across each copy. Both directions signal a change, including rollover."
  )
)]
fn next_marker(word: u32) -> Result<u32, Never> {
  Ok(word.wrapping_add(1))
}

enum FramePhase {
  Published,
  Drawing,
}

impl Viewer {
  fn phase(&self) -> Result<FramePhase, Never> {
    Ok(match self.sequence & 1 {
      0 => FramePhase::Published,
      _ => FramePhase::Drawing,
    })
  }

  pub(super) fn conceal(&mut self) -> Result<(), Never> {
    let Ok(()) = self.begin();
    let Ok(next) = next_marker(self.seat_epoch);
    self.seat_epoch = next;
    LocalDeviceAccess::run(self.header.write(
      console_program_contract::services::desktop::VIEWER_SEAT_EPOCH,
      self.seat_epoch,
    ))
  }

  pub(super) fn poll(&mut self) -> Result<Option<crate::input::Turn>, Never> {
    match &mut self.input {
      Some(input) => input.poll().run(&mut Header(&mut self.header)),
      None => Ok(None),
    }
  }

  fn advance(&mut self) -> Result<(), Never> {
    let Ok(next) = next_marker(self.sequence);
    self.sequence = next;
    LocalDeviceAccess::run(self.header.write(8, self.sequence))
  }

  pub(super) fn begin(&mut self) -> Result<(), Never> {
    let Ok(phase) = self.phase();

    match phase {
      FramePhase::Published => {
        let Ok(()) = crate::input::FRAME_LOG.begin();
        self.advance()
      }
      FramePhase::Drawing => Ok(()),
    }
  }

  pub(super) fn publish(&mut self) -> Result<(), Never> {
    let Ok(()) = self.commit();
    crate::input::FRAME_LOG.flush(&mut crate::serial::Serial)
  }

  #[doc = "Restore the preceding generation on idle turns so readers can reuse its damage metadata."]
  fn commit(&mut self) -> Result<(), Never> {
    let Ok(span) = FirmwareDisplay::run(display::damage());

    match Emptiness::from(span.is_empty()) {
      Emptiness::Empty => return self.restore_marker(),
      Emptiness::NonEmpty => {}
    }

    let Ok(()) = self.begin();
    let (first, end) = match (u32::try_from(span.start), u32::try_from(span.end)) {
      (Ok(first), Ok(end @ ..=1_024_000)) => (first, end),
      _ => (0, 1_024_000),
    };
    let Ok(()) = LocalDeviceAccess::run(self.header.write(12, u32::from_le_bytes(*b"SPAN")));
    let Ok(()) = LocalDeviceAccess::run(self.header.write(16, first));
    let Ok(()) = LocalDeviceAccess::run(self.header.write(20, end));
    self.advance()
  }

  fn restore_marker(&mut self) -> Result<(), Never> {
    let Ok(phase) = self.phase();

    match phase {
      FramePhase::Published => Ok(()),
      FramePhase::Drawing => {
        self.sequence &= !1;
        LocalDeviceAccess::run(self.header.write(8, self.sequence))
      }
    }
  }
}

#[doc = "Only the virtual Q35 viewer supplies this 4 MiB display at 00:0e.0."]
#[doc = "The first page carries the mode request and acknowledgement. Other machines keep the firmware display."]
pub(super) fn open_viewer(
  machine: crate::xhci::Machine,
  seat: console_operating_system_consoleos::login::seat::State,
) -> Result<Option<Viewer>, Never> {
  match machine {
    crate::xhci::Machine::Physical => return Ok(None),
    crate::xhci::Machine::Virtual => {}
  }

  let Ok(mapping) = viewer_mapping();
  let header = match mapping {
    Some(mapped) => mapped,
    None => return Ok(None),
  };
  let Ok(mode) = LocalDeviceAccess::run(header.read::<u32, _>(0));

  match Equality::from(mode == u32::from_le_bytes(*b"COS1")) {
    Equality::Equal => attach_viewer(header, seat),
    Equality::Unequal => Ok(None),
  }
}

fn viewer_mapping() -> Result<Option<Dma>, Never> {
  let found = match LocalConfiguration::run(pci::controllers(Scope::Viewer)) {
    Ok(controllers) => controllers,
    Err(_unavailable) => return Ok(None),
  };
  let Ok(mut cards) = found.all();
  let card = match (cards.next(), cards.next()) {
    (Some(single), None) => single,
    (None, _) | (Some(_), Some(_)) => return Ok(None),
  };
  viewer_memory(card)
}

fn viewer_memory(card: Function) -> Result<Option<Dma>, Never> {
  let Ok(id) = card.requester();
  let Ok(address) = LocalConfiguration::run(card.memory_bar(2));
  let base = match (id.0, address) {
    (0x70, Some(mapped @ 0x1_0000_0000..=0x7fff_ffc0_0000)) => mapped,
    _ => return Ok(None),
  };

  match base & 0x3f_ffff {
    0 => {
      let Ok(()) = LocalConfiguration::run(card.memory_space());
      Ok(Some(Dma(base)))
    }
    _ => Ok(None),
  }
}

fn attach_viewer(
  mut header: Dma,
  seat: console_operating_system_consoleos::login::seat::State,
) -> Result<Option<Viewer>, Never> {
  let Ok(pixels) = header.address(4096);
  let graphics = crate::firmware::Graphics {
    base: pixels,
    pixels: 1_024_000,
    panel: Panel {
      width: Pixels(1280),
      height: Pixels(800),
      scan_line: Pixels(1280),
    },
    channels: console_operating_system_consoleos::display::Channels::BlueFirst,
  };
  let Ok(opened) = FirmwareDisplay::run(display::open(Some(graphics)));

  match opened {
    display::Opened::NothingLent | display::Opened::Rejected(_) => Ok(None),
    display::Opened::Rendered(_) => {
      let Ok(()) = LocalDeviceAccess::run(header.write(8, 1_u32));
      let Ok(request) = LocalDeviceAccess::run(header.read::<u32, _>(REQUEST));
      let Ok(input) = viewer::Input::negotiate(request, seat);
      let response = input.as_ref().map_or(0, |_| VERSION);
      let Ok(()) = LocalDeviceAccess::run(header.write(ACCEPT, response));
      let Ok(()) = LocalDeviceAccess::run(header.write(4, u32::from_le_bytes(*b"BGRX")));
      let Ok(()) = crate::input::detail(format_args!("Viewer framebuffer ready"));
      Ok(Some(Viewer {
        header,
        sequence: 1,
        seat_epoch: 0,
        input,
      }))
    }
  }
}

fn adapter() -> Result<Function, Unsupported> {
  let found = LocalConfiguration::run(pci::controllers(Scope::VirtualDisplay))
    .map_err(|_too_many| Unsupported::Topology)?;
  let Ok(mut functions) = found.all();
  let function = functions.next().ok_or(Unsupported::Topology)?;
  let Ok(id) = function.requester();
  let () = (id.0 == 0x100).then_some(()).ok_or(Unsupported::Topology)?;
  functions
    .next()
    .is_none()
    .then_some(function)
    .ok_or(Unsupported::Topology)
}

fn mapping(card: Function) -> Result<(u64, Dma), Unsupported> {
  let Ok(framebuffer) = LocalConfiguration::run(card.bar());
  let base = framebuffer.ok_or(Unsupported::Mapping)?;
  let Ok(memory) = LocalConfiguration::run(card.memory_bar(2));
  let registers = memory.ok_or(Unsupported::Mapping)?;
  connection::validate(connection::Bars { base, registers })
    .map_err(|_invalid| Unsupported::Mapping)?;
  let Ok(()) = LocalConfiguration::run(card.memory_space());
  Ok((base, Dma(registers)))
}

fn configure(mut registers: Dma) -> Result<(), Unsupported> {
  let Ok(identifier) = LocalDeviceAccess::run(registers.read::<u16, _>(0x500));

  match identifier {
    0xb0c5 => {}
    _ => return Err(Unsupported::Controller),
  }

  let Ok(capacity) = LocalDeviceAccess::run(registers.read::<u16, _>(0x514));
  (capacity >= 256)
    .then_some(())
    .ok_or(Unsupported::Framebuffer)?;

  for (offset, value) in [
    (0x508, 0u16),
    (0x502, 2560),
    (0x504, 1600),
    (0x506, 32),
    (0x50c, 2560),
    (0x510, 0),
    (0x512, 0),
    (0x508, 0x41),
  ] {
    let Ok(()) = LocalDeviceAccess::run(registers.write(offset, value));
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "only the dedicated Q35 display may lend this PCI framebuffer"
  )
)]
fn connect() -> Result<Screen<'static>, Unsupported> {
  let card = adapter()?;
  let (base, registers) = mapping(card)?;
  configure(registers)?;
  let region = FramebufferRegion {
    base,
    pixels: Pixels(4096000),
  };
  let panel = Panel {
    width: Pixels(2560),
    height: Pixels(1600),
    scan_line: Pixels(2560),
  };
  // SAFETY: this firmware identity maps the assigned 32-bit BAR. Its
  // disjoint 16 MiB VRAM covers the selected 32-bit mode and is kept
  // exclusively until the screen is retired before ACPI ejection.
  // SAFETY REVIEW: owner=virtual display | bounds=validated Q35 framebuffer region excluding control page | lifetime=until monitor detach | synchronization=exclusive screen writer on boot processor
  unsafe { Screen::from_framebuffer(region, panel) }.map_err(|_fault| Unsupported::Framebuffer)
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn move_screen(&mut self) -> Result<Action, Never> {
    let Ok(pending) = self.workspace.pending();
    let Ok(request) = Request::toggle(pending);
    let Ok(change) = self.monitor.0.handle(request).run(&mut Bridge);

    match change {
      Change::Switched => {
        let Ok(()) = self.restore_appearance();
        let Ok(()) = self.restore_workspace();
        let Ok(()) = line(format_args!("Display changed"));
      }
      Change::Unavailable => {
        let Ok(()) = line(format_args!("External display unavailable"));
      }
      Change::Detached | Change::Unchanged => {}
    }

    Ok(Action::Continue)
  }

  #[doc = "Repainting can enter a user process that rearms and masks the APIC timer. Release the old guard first."]
  pub(super) fn poll_display(&mut self) -> Result<(), Never> {
    let Ok(change) = self.monitor.0.handle(Request::Poll).run(&mut Bridge);

    match change {
      Change::Detached => {
        let Ok(()) = self.access.release_timer();
        self.panels = super::panels::Panels::default();
        let Ok(()) = self.player.close();
        let Ok(()) = self.restore_appearance();
        let Ok(()) = self.resume();
        line(format_args!("External display detached"))
      }
      Change::Unchanged | Change::Unavailable | Change::Switched => Ok(()),
    }
  }
}
