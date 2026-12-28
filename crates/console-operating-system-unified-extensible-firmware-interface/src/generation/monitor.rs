//! Optional, preallocated Bochs display on the only hotplug bridge of
//! the Q35 fixture. The display never receives bus-master authority.
use super::{Action, Never, Session, SessionFiles, line, power::Power};
use crate::{
  display::{self, FirmwareDisplay},
  pci::{self, Function, LocalConfiguration, Scope},
  virtio::{Dma, LocalDeviceAccess, Ports, Register},
};
use console_operating_system_consoleos::display::{FramebufferRegion, Panel, Pixels, Screen};

mod connection;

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
