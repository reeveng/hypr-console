//! QEMU resets APIC ID 1 with INIT, then SIPI enters the reserved page
//! at CS:0. No stack accesses until long mode has the kernel identity map.
//! The real-mode stub enables PAE, OSFXSR and OSXMMEXCPT, then long mode
//! and NX. A far jump through offset 268 switches to the 64-bit entry.
use super::{Error, Processor, enter};
use crate::timer;
use console_core_number_conversion::{fixed_index, index};
use console_kernel::interrupts::LocalController;
use core::arch::{asm, global_asm};

// SAFETY REVIEW: owner=secondary processor | bounds=stub before byte 256 and fixed fields through byte 311 | lifetime=until transfer into permanent kernel text | synchronization=INIT and SIPI follow publication fence
global_asm!(
  ".balign 16",
  ".global console_ap_start",
  "console_ap_start:",
  ".code16",
  "cli",
  "cld",
  "mov ax, cs",
  "mov ds, ax",
  "lgdt [256]",
  "mov eax, 0x620",
  "mov cr4, eax",
  "mov eax, dword ptr [264]",
  "mov cr3, eax",
  "mov ecx, 0xc0000080",
  "rdmsr",
  "or eax, 0x900",
  "wrmsr",
  "mov esi, dword ptr [276]",
  "mov edi, dword ptr [280]",
  "mov eax, 0x80010033",
  "mov cr0, eax",
  ".byte 0x66, 0xff, 0x2e, 0x0c, 0x01",
  ".code64",
  ".global console_ap_long",
  "console_ap_long:",
  "mov ax, 16",
  "mov ds, ax",
  "mov es, ax",
  "mov ss, ax",
  "mov esp, esi",
  "mov edi, edi",
  "fninit",
  "call {entry}",
  "ud2",
  entry = sym enter,
);

// SAFETY REVIEW: owner=kernel image | bounds=two labels in one contiguous assembly section | lifetime=whole boot | synchronization=immutable linker symbols
unsafe extern "C" {
  static console_ap_start: u8;
  static console_ap_long: u8;
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The bootstrap CPU snapshots its paging controls and builds the sole real-mode trampoline before transfer to the second CPU."
  )
)]
pub(super) fn launch(processor: Processor) -> Result<(), Error> {
  let Processor { page, top, memory } = processor;
  let root: u64;

  // SAFETY: privileged read on the boot processor, before any user dispatch.
  // SAFETY REVIEW: owner=boot CPU | bounds=one CR3 snapshot | lifetime=before any task dispatch | synchronization=read-only on current processor
  unsafe { asm!("mov {}, cr3", out(reg) root, options(nomem, nostack, preserves_flags)) };

  let controls: u64;

  // SAFETY: the boot processor runs in long mode at ring zero.
  // SAFETY REVIEW: owner=boot CPU | bounds=one CR4 snapshot | lifetime=before any task dispatch | synchronization=read-only on current processor
  unsafe { asm!("mov {}, cr4", out(reg) controls, options(nomem, nostack, preserves_flags)) };

  crate::userspace::validate_controls(controls)?;
  let start = core::ptr::addr_of!(console_ap_start);
  let Ok(first) = fixed_index(start.addr());
  let Ok(long) = fixed_index(core::ptr::addr_of!(console_ap_long).addr());
  let length = long.checked_sub(first).ok_or(Error::ProcessorControls)?;
  let count = match length {
    1..=256 => length,
    _ => return Err(Error::ProcessorControls),
  };
  let Ok(bytes) = index(count);
  let base = u32::try_from(page).map_err(|_| Error::ProcessorControls)?;
  let Ok(at) = index(base);
  let destination = core::ptr::with_exposed_provenance_mut::<u8>(at);
  let address = u32::try_from(core::ptr::from_mut(memory).expose_provenance())
    .map_err(|_| Error::ProcessorControls)?;
  let gdt = base.checked_add(288).ok_or(Error::ProcessorControls)?;
  let tables = u32::try_from(root).map_err(|_| Error::ProcessorControls)?;
  let entry = u32::try_from(long).map_err(|_| Error::ProcessorControls)?;
  let stack = u32::try_from(top).map_err(|_| Error::ProcessorControls)?;

  // SAFETY: boot removed this entire page from the allocator. The assembler
  // labels delimit one contiguous position-independent stub. All fields fit
  // below byte 312 and become immutable before sending the startup interrupt.
  // SAFETY REVIEW: owner=secondary startup reservation | bounds=1 to 256 code bytes and fields through byte 311 | lifetime=entire boot including delayed SIPI | synchronization=sole writer before publication fence
  unsafe {
    start.copy_to_nonoverlapping(destination, bytes);
    destination.add(256).cast::<u16>().write(23);
    destination.add(258).cast::<u32>().write_unaligned(gdt);
    destination.add(264).cast::<u32>().write(tables);
    destination.add(268).cast::<u32>().write(entry);
    destination.add(272).cast::<u16>().write(8);
    destination.add(276).cast::<u32>().write(stack);
    destination.add(280).cast::<u32>().write(address);
    destination.add(288).cast::<[u64; 3]>().write([
      0,
      0x00af_9a00_0000_ffff,
      0x00cf_9200_0000_ffff,
    ]);
  }

  let Ok(controller) = timer::enable_controller();
  core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
  send(controller, 0x4500)?;

  for _ in 0..100_000 {
    core::hint::spin_loop();
  }

  send(controller, 0x4600 | base.div_euclid(4096))
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "Only the boot processor may write the xAPIC command pair during startup."
  )
)]
fn send(controller: LocalController, command: u32) -> Result<(), Error> {
  match controller {
    LocalController::Disabled => return Err(Error::ProcessorControls),
    LocalController::RegisterMapped => {
      let Ok(()) = timer::write_msr(0x830, 0x1_0000_0000 | u64::from(command));
    }
    LocalController::MemoryMapped(base) => {
      let Ok(address) = index(base.0);
      let page = core::ptr::with_exposed_provenance_mut::<u8>(address);

      // SAFETY: xAPIC mode provides the identity-mapped interrupt command
      // registers. This processor is the sole sender, with interrupts masked.
      // SAFETY REVIEW: owner=boot CPU local APIC | bounds=aligned command words at 0x310 and 0x300 | lifetime=during secondary startup | synchronization=interrupts masked, high word before low
      unsafe {
        page.add(0x310).cast::<u32>().write_volatile(0x0100_0000);
        page.add(0x300).cast::<u32>().write_volatile(command);
      }
    }
  }

  Ok(())
}
