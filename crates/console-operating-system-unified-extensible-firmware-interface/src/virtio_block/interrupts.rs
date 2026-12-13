//! One MSI-X queue interrupt on the QEMU bootstrap CPU. Waiting code snapshots
//! arrivals with IF clear so testing the snapshot and entering HLT cannot lose
//! a wake.

use core::arch::asm;
use core::ptr;
use core::sync::atomic::{AtomicU64, Ordering};

use console_core_never::Never;

use crate::{
  pci::{Function, LocalConfiguration, MsixControl},
  timer,
};

use super::{Error, Ports, Register};

pub(super) const NUMBER: u8 = 0x51;
const MSI_X: u8 = 0x11;
const ENABLED: u32 = 1 << 31;
const MASKED: u32 = 1 << 30;
const LAPIC_BOOT_CPU: u32 = 0xfee0_0000;
const UNASSIGNED: u32 = 0xffff;

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the processor enters the interrupt gate without passing a Rust reference"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  allow(
    explicit068_no_global_mutable_state,
    reason = "only the interrupt gate counts arrivals on the bootstrap CPU"
  )
)]
static ARRIVALS: AtomicU64 = AtomicU64::new(0);

pub(super) fn arrived() -> Result<(), Never> {
  let _previous = ARRIVALS.fetch_add(1, Ordering::SeqCst);
  timer::LocalInterruptTimer::run(timer::end_interrupt())
}

pub(super) struct Wake(u64);

pub(super) enum Interrupt {
  Arrived,
  Pending,
}

impl Wake {
  pub(super) fn arm() -> Result<Self, Never> {
    Ok(Self(ARRIVALS.load(Ordering::SeqCst)))
  }

  pub(super) fn take(&mut self) -> Result<Interrupt, Never> {
    let arrivals = ARRIVALS.load(Ordering::SeqCst);
    let delivery = match arrivals.cmp(&self.0) {
      core::cmp::Ordering::Equal => Interrupt::Pending,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Interrupt::Arrived,
    };
    self.0 = arrivals;
    Ok(delivery)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this bounded instruction window delivers pending interrupts"
    )
  )]
  pub(super) fn allow_delivery() -> Result<(), Never> {
    // SAFETY: the boot CPU has installed all gates, masked the legacy PIC,
    // and enabled only the interrupt sources owned by the experiment.
    unsafe { asm!("sti", "nop", "cli", options(nostack)) };

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this instruction window atomically enables interrupts and halts"
    )
  )]
  pub(super) fn park() -> Result<(), Never> {
    // SAFETY: the caller holds IF clear and has armed the periodic deadline
    // timer. The STI interrupt shadow covers HLT, so even an interrupt pending
    // in the controller before this instruction wakes the CPU.
    unsafe { asm!("sti", "hlt", "cli", options(nostack)) };

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the measurements read the CPU timestamp counter"
  )
)]
pub(super) fn timestamp() -> Result<u64, Never> {
  let low: u32;
  let high: u32;

  // SAFETY: the test runs entirely on the x86-64 bootstrap CPU. The fences
  // order the timestamp against the block queue accesses being measured.
  unsafe {
    asm!("lfence", "rdtsc", "lfence", out("eax") low, out("edx") high,
      options(nostack, preserves_flags));
  }

  Ok(u64::from(high).wrapping_shl(32) | u64::from(low))
}

pub(super) struct Route {
  function: Function,
  offset: u32,
  header: u32,
}

impl Route {
  pub(super) fn install(function: Function, ports: &Ports) -> Result<Self, Error> {
    let (offset, header) = capability(function)?;
    let route = Self {
      function,
      offset,
      header,
    };
    let Ok(table) = LocalConfiguration::run(function.read(offset.saturating_add(4)));
    let Ok(mapped_base) = LocalConfiguration::run(function.memory_bar(table & 7));
    let base = mapped_base.ok_or(Error::Interrupt)?;
    let address = base
      .checked_add(u64::from(table & !7))
      .ok_or(Error::Interrupt)?;
    let Ok(()) = LocalConfiguration::run(function.memory_space());
    let Ok(()) = LocalConfiguration::run(function.write_interrupt_control(MsixControl {
      offset,
      word: header | ENABLED | MASKED,
    }));
    let Ok(()) = program_entry(address);

    let Ok(()) = super::LocalDeviceAccess::run(ports.write(Register::ConfigVector, UNASSIGNED));
    let Ok(()) = super::LocalDeviceAccess::run(ports.write(Register::QueueVector, 0));
    let Ok(selected) = super::LocalDeviceAccess::run(ports.read(Register::QueueVector));

    match selected {
      0 => {
        let Ok(()) = LocalConfiguration::run(function.write_interrupt_control(MsixControl {
          offset,
          word: (header | ENABLED) & !MASKED,
        }));
        Ok(route)
      }
      _ => Err(Error::Interrupt),
    }
  }
}

impl Drop for Route {
  fn drop(&mut self) {
    let Ok(()) = LocalConfiguration::run(self.function.write_interrupt_control(MsixControl {
      offset: self.offset,
      word: self.header & !ENABLED,
    }));
  }
}

fn capability(function: Function) -> Result<(u32, u32), Error> {
  let Ok(status) = LocalConfiguration::run(function.read(4));

  match status & 0x0010_0000 {
    0 => return Err(Error::Interrupt),
    _ => {}
  }

  let Ok(pointer) = LocalConfiguration::run(function.read(0x34));
  let [mut next, ..] = pointer.to_le_bytes();

  for _ in 0..48 {
    let offset = u32::from(next & !3);

    match offset {
      0x40..=0xf4 => {}
      _ => return Err(Error::Interrupt),
    }

    let Ok(header) = LocalConfiguration::run(function.read(offset));
    let [id, following, ..] = header.to_le_bytes();

    match id {
      MSI_X => return Ok((offset, header)),
      _ => next = following,
    }
  }

  Err(Error::Interrupt)
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the x86-64 MSI-X address is converted at the pointer boundary"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the MSI-X table requires volatile MMIO writes"
  )
)]
fn program_entry(address: u64) -> Result<(), Never> {
  let word = usize::from_le_bytes(address.to_le_bytes());
  let pointer = ptr::with_exposed_provenance_mut::<u32>(word);

  // SAFETY: QEMU places entry zero in a firmware-mapped memory BAR. The
  // capability supplies the aligned table offset and MSI-X is function-masked.
  unsafe {
    pointer.add(3).write_volatile(1);
    pointer.write_volatile(LAPIC_BOOT_CPU);
    pointer.add(1).write_volatile(0);
    pointer.add(2).write_volatile(u32::from(NUMBER));
    pointer.add(3).write_volatile(0);
  }

  Ok(())
}
