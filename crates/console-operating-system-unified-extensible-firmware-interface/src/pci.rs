//! PCI configuration access for the legacy segment-zero host bridge.
//! Discovery follows only the secondary buses assigned by firmware.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_computer_concepts::Equality;
use core::arch::asm;
use core::cmp::Ordering;

use console_core_never::Never;
use console_core_state_machine::portable::Effect;

use crate::ivrs::Requester;

const CONFIG_ADDRESS: u16 = 0xcf8;
const CONFIG_DATA: u16 = 0xcfc;
const QEMU_XHCI: u32 = 0x000d_1b36;
#[cfg(feature = "virtio-block-smoke")]
const VIRTIO_TRANSITIONAL_BLOCK: u32 = 0x1001_1af4;
const SERIAL_BUS_USB_XHCI: u32 = 0x0c_03_30;
const PCI_BRIDGE: u32 = 0x0604;
#[cfg(feature = "virtio-block-smoke")]
const IO_SPACE: u16 = 1;
const MEMORY_SPACE: u16 = 1 << 1;
const BUS_MASTER: u16 = 1 << 2;
const INTERRUPT_DISABLE: u16 = 1 << 10;

#[derive(Clone, Copy)]
pub(super) struct Function(u16);

pub(super) trait Configuration {
  fn read(&mut self, function: Function, offset: u32) -> Result<u32, Never>;

  fn write_command(&mut self, function: Function, command: u16) -> Result<(), Never>;

  #[cfg(feature = "virtio-block-smoke")]
  fn write_interrupt_control(
    &mut self,
    function: Function,
    control: MsixControl,
  ) -> Result<(), Never>;
}

pub(super) struct LocalConfiguration;

impl LocalConfiguration {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

#[cfg(feature = "virtio-block-smoke")]
pub(super) struct MsixControl {
  pub(super) offset: u32,
  pub(super) word: u32,
}

#[derive(Clone, Copy)]
pub(super) enum Scope {
  Emulated,
  Remapped,
  #[cfg(feature = "virtio-block-smoke")]
  VirtualBlock,
  #[cfg(feature = "native-network")]
  VirtualNetwork,
  #[cfg(feature = "installed-generation")]
  VirtualAudio,
  #[cfg(feature = "installed-generation")]
  VirtualDisplay,
  #[cfg(feature = "installed-generation")]
  Viewer,
}

pub(super) enum Master {
  Enabled,
  Disabled,
}

#[derive(Debug)]
pub(super) struct TooManyControllers;

pub(super) struct Controllers([Option<Function>; 16]);

impl Controllers {
  pub(super) fn all(self) -> Result<impl Iterator<Item = Function>, Never> {
    Ok(self.0.into_iter().flatten())
  }
}

struct Discovery {
  buses: [bool; 256],
  functions: Controllers,
  scope: Scope,
}

#[must_use = "provide access to PCI configuration space"]
pub(super) fn controllers<Dependency: Configuration>(
  scope: Scope,
) -> impl Effect<Controllers, TooManyControllers, Dependency> {
  move |configuration: &mut Dependency| discover(scope, configuration)
}

fn discover(
  scope: Scope,
  configuration: &mut impl Configuration,
) -> Result<Controllers, TooManyControllers> {
  let mut discovery = Discovery {
    buses: [false; 256],
    functions: Controllers([None; 16]),
    scope,
  };
  let Ok(()) = discovery.mark(0);

  for bus in 0..=u8::MAX {
    let () = discovery.visit(bus, configuration)?;
  }

  Ok(discovery.functions)
}

impl Discovery {
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the PCI bus number becomes a Rust array index"
    )
  )]
  fn mark(&mut self, bus: u8) -> Result<(), Never> {
    match self.buses.get_mut(usize::from(bus)) {
      Some(entry) => *entry = true,
      None => {}
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the PCI bus number becomes a Rust array index"
    )
  )]
  fn visit(
    &mut self,
    bus: u8,
    configuration: &mut impl Configuration,
  ) -> Result<(), TooManyControllers> {
    match self.buses.get(usize::from(bus)) {
      Some(true) => {}
      Some(false) | None => return Ok(()),
    }

    self.visit_device(bus, configuration)
  }

  fn visit_device(
    &mut self,
    bus: u8,
    configuration: &mut impl Configuration,
  ) -> Result<(), TooManyControllers> {
    for device in 0..32_u16 {
      let base = u16::from(bus).wrapping_shl(8) | device.wrapping_shl(3);
      let Ok(id) = configuration.read(Function(base), 0);

      match id & 0xffff {
        0xffff => continue,
        _ => {}
      }

      self.visit_functions(bus, configuration, base)?;
    }

    Ok(())
  }

  fn visit_functions(
    &mut self,
    bus: u8,
    configuration: &mut impl Configuration,
    base: u16,
  ) -> Result<(), TooManyControllers> {
    let Ok(header) = configuration.read(Function(base), 0x0c);
    let limit = match header & 0x0080_0000 {
      0 => 1,
      _ => 8,
    };

    for number in 0..limit {
      let () = self.function(bus, Function(base | number), configuration)?;
    }

    Ok(())
  }

  fn function(
    &mut self,
    bus: u8,
    function: Function,
    configuration: &mut impl Configuration,
  ) -> Result<(), TooManyControllers> {
    let Ok(class) = configuration.read(function, 8);

    match Equality::from(class.wrapping_shr(16) == PCI_BRIDGE) {
      Equality::Equal => {
        let Ok(bridge) = configuration.read(function, 0x18);
        let [_, secondary, subordinate, _] = bridge.to_le_bytes();

        match (secondary.cmp(&bus), secondary.cmp(&subordinate)) {
          (Ordering::Greater, Ordering::Less | Ordering::Equal) => {
            let Ok(()) = self.mark(secondary);
          }
          (Ordering::Less | Ordering::Equal, _) | (_, Ordering::Greater) => {}
        }
      }
      Equality::Unequal => {}
    }

    let Ok(id) = configuration.read(function, 0);
    let Ok(controller) = matches(self.scope, ClassCode(class), id);

    self.remember_controller(function, controller)
  }

  fn remember_controller(
    &mut self,
    function: Function,
    controller: Match,
  ) -> Result<(), TooManyControllers> {
    match controller {
      Match::Controller => {
        let vacant = self
          .functions
          .0
          .iter_mut()
          .find(|entry| entry.is_none())
          .ok_or(TooManyControllers);
        let slot = vacant?;
        *slot = Some(function);
      }
      Match::Other => {}
    }

    Ok(())
  }
}

enum Match {
  Controller,
  Other,
}

struct ClassCode(u32);

fn matches(scope: Scope, ClassCode(class): ClassCode, id: u32) -> Result<Match, Never> {
  Ok(match (scope, class.wrapping_shr(8), id) {
    (Scope::Emulated | Scope::Remapped, SERIAL_BUS_USB_XHCI, _) => {
      return usb_controller(scope, id);
    }
    #[cfg(feature = "virtio-block-smoke")]
    (Scope::VirtualBlock, _, VIRTIO_TRANSITIONAL_BLOCK) => Match::Controller,
    #[cfg(feature = "native-network")]
    (Scope::VirtualNetwork, 0x02_00_00, 0x1000_1af4) => Match::Controller,
    #[cfg(feature = "installed-generation")]
    (Scope::VirtualDisplay, 0x03_80_00, 0x1111_1234)
    | (Scope::Viewer, 0x05_00_00, 0x1110_1af4)
    | (Scope::VirtualAudio, 0x04_01_00, 0x2415_8086) => Match::Controller,
    (_, _, _) => Match::Other,
  })
}

fn usb_controller(scope: Scope, id: u32) -> Result<Match, Never> {
  Ok(match (scope, id) {
    (Scope::Emulated | Scope::Remapped, QEMU_XHCI)
    | (Scope::Remapped, 0x15b9_1022 | 0x15ba_1022 | 0x15c0_1022 | 0x15c1_1022) => {
      Match::Controller
    }
    _ => Match::Other,
  })
}

impl Function {
  pub(super) fn requester(self) -> Result<Requester, Never> {
    Ok(Requester(self.0))
  }
}

impl Configuration for LocalConfiguration {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this function performs the x86 configuration-data port read"
    )
  )]
  fn read(&mut self, function: Function, offset: u32) -> Result<u32, Never> {
    let Ok(()) = select(function, offset);
    let value;

    // SAFETY: select latched this aligned DWORD in configuration space.
    // SAFETY REVIEW: owner=PCI configuration driver | bounds=selected DWORD in configuration space | lifetime=one read after address selection | synchronization=boot CPU with interrupts masked
    unsafe {
      asm!("in eax, dx", in("dx") CONFIG_DATA, out("eax") value,
        options(nostack, preserves_flags));
    }

    Ok(value)
  }

  #[cfg(feature = "virtio-block-smoke")]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this writes the PCI MSI-X control word"
    )
  )]
  fn write_interrupt_control(
    &mut self,
    function: Function,
    MsixControl { offset, word }: MsixControl,
  ) -> Result<(), Never> {
    let Ok(()) = select(function, offset);

    // SAFETY: this is an aligned DWORD in this function's PCI capability space.
    // SAFETY REVIEW: owner=PCI configuration driver | bounds=one aligned capability DWORD | lifetime=one write after address selection | synchronization=boot CPU with interrupts masked
    unsafe {
      asm!("out dx, eax", in("dx") CONFIG_DATA, in("eax") word,
        options(nostack, preserves_flags));
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this function performs the PCI command register word write"
    )
  )]
  fn write_command(&mut self, function: Function, command: u16) -> Result<(), Never> {
    let Ok(()) = select(function, 4);

    // SAFETY: CONFIG_DATA addresses the command register. The word write leaves PCI status alone.
    // SAFETY REVIEW: owner=PCI configuration driver | bounds=one command word excluding status | lifetime=while command register selected | synchronization=boot CPU with interrupts masked
    unsafe {
      asm!("out dx, ax", in("dx") CONFIG_DATA, in("ax") command,
        options(nostack, preserves_flags));
    }

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this function sets the x86 configuration-address port"
  )
)]
fn select(function: Function, offset: u32) -> Result<(), Never> {
  let address = 0x8000_0000 | u32::from(function.0).wrapping_shl(8) | offset;

  // SAFETY: only the boot CPU performs the paired PCI config accesses, with interrupts masked.
  // SAFETY REVIEW: owner=PCI configuration driver | bounds=one configuration address latch | lifetime=through the paired data operation | synchronization=boot CPU with interrupts masked
  unsafe {
    asm!("out dx, eax", in("dx") CONFIG_ADDRESS, in("eax") address,
      options(nostack, preserves_flags));
  }

  Ok(())
}

impl Function {
  #[cfg(feature = "virtio-block-smoke")]
  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn read<Dependency: Configuration>(
    self,
    offset: u32,
  ) -> impl Effect<u32, Never, Dependency> {
    move |configuration: &mut Dependency| configuration.read(self, offset)
  }

  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn bar<Dependency: Configuration>(
    self,
  ) -> impl Effect<Option<u64>, Never, Dependency> {
    self.memory_bar(0)
  }

  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn memory_bar<Dependency: Configuration>(
    self,
    index: u32,
  ) -> impl Effect<Option<u64>, Never, Dependency> {
    move |configuration: &mut Dependency| self.read_memory_bar(index, configuration)
  }

  fn read_memory_bar(
    self,
    index: u32,
    configuration: &mut impl Configuration,
  ) -> Result<Option<u64>, Never> {
    let offset = 0x10_u32.within_limits_add(index.within_limits_multiply(4));
    let low = match index {
      0..=5 => {
        let Ok(value) = configuration.read(self, offset);
        value
      }
      _ => return Ok(None),
    };
    let high = match (low & 0b111, index) {
      (0b000, _) => 0,
      (0b100, 0..=4) => {
        let Ok(high) = configuration.read(self, offset.within_limits_add(4));

        high
      }
      _ => return Ok(None),
    };
    let base = u64::from(high).wrapping_shl(32) | u64::from(low & !0xf);

    checked_bar(base)
  }

  #[cfg(feature = "virtio-block-smoke")]
  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn write_interrupt_control<Dependency: Configuration>(
    self,
    control: MsixControl,
  ) -> impl Effect<(), Never, Dependency> {
    move |configuration: &mut Dependency| configuration.write_interrupt_control(self, control)
  }

  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn memory_space<Dependency: Configuration>(
    self,
  ) -> impl Effect<(), Never, Dependency> {
    move |configuration: &mut Dependency| {
      let Ok(word) = self.command_word(configuration);

      configuration.write_command(self, word | MEMORY_SPACE)
    }
  }

  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn bus_master<Dependency: Configuration>(
    self,
    state: Master,
  ) -> impl Effect<(), Never, Dependency> {
    self.master(state, MEMORY_SPACE)
  }

  #[must_use = "provide access to PCI configuration space"]
  fn master<Dependency: Configuration>(
    self,
    state: Master,
    address_space: u16,
  ) -> impl Effect<(), Never, Dependency> {
    move |configuration: &mut Dependency| {
      let Ok(word) = self.command_word(configuration);
      let space = word | address_space | INTERRUPT_DISABLE;
      let command = match state {
        Master::Enabled => space | BUS_MASTER,
        Master::Disabled => space & !BUS_MASTER,
      };

      configuration.write_command(self, command)
    }
  }

  #[cfg(feature = "virtio-block-smoke")]
  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn io_bar<Dependency: Configuration>(
    self,
  ) -> impl Effect<Option<u16>, Never, Dependency> {
    move |configuration: &mut Dependency| {
      let Ok(bar) = configuration.read(self, 0x10);

      Ok(match (bar & 1, u16::try_from(bar & !3)) {
        (1, Ok(base @ 1..)) => Some(base),
        _ => None,
      })
    }
  }

  #[cfg(feature = "virtio-block-smoke")]
  #[must_use = "provide access to PCI configuration space"]
  pub(super) fn io_master<Dependency: Configuration>(
    self,
    state: Master,
  ) -> impl Effect<(), Never, Dependency> {
    self.master(state, IO_SPACE)
  }

  fn command_word(self, configuration: &mut impl Configuration) -> Result<u16, Never> {
    let Ok(value) = configuration.read(self, 4);
    let [low, high, _, _] = value.to_le_bytes();

    Ok(u16::from_le_bytes([low, high]))
  }
}

fn checked_bar(base: u64) -> Result<Option<u64>, Never> {
  Ok(match base {
    0 => None,
    address => Some(address),
  })
}
