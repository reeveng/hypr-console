//! Register boundary for the isolated native processes. No buffer address
//! crosses the gate. Interrupts may copy into the process's reserved space,
//! so the compiler must treat every trap as a memory barrier.

#[path = "../../console-operating-system-consoleos-interprocess-communication/src/system_call/wire.rs"]
pub mod call;

use crate::frame::{Call, Entry};
use core::arch::{asm, naked_asm};
use core::panic::PanicInfo;

#[unsafe(naked)]
#[unsafe(no_mangle)]
extern "sysv64" fn efi_main() -> ! {
  // SAFETY: the loader provides an aligned stack. Preserve the four argument
  // registers and R8, move the action into SysV's sixth argument, then call.
  // SAFETY REVIEW: owner=isolated process | bounds=one stack page | lifetime=one generation | synchronization=single vCPU
  naked_asm!("mov r9, rax", "call {}", sym start);
}

extern "sysv64" fn start(
  handle: u64,
  argument: u64,
  value: u64,
  extra: u64,
  extension: u64,
  action: u64,
) -> ! {
  crate::serve(Entry {
    call: Call {
      handle,
      argument,
      action,
      value,
      extra,
    },
    extension,
  })
}

#[must_use]
pub fn invoke(mut message: Call) -> Call {
  // SAFETY: the supervisor saves the context and resumes with the same
  // handle and argument. Only the block driver receives a new value and
  // extra word on completion. No borrow of a private buffer spans a trap.
  // SAFETY REVIEW: owner=isolated process | bounds=five scalar registers | lifetime=one trap | synchronization=one outstanding operation
  unsafe {
    asm!(
      "int {vector}",
      vector = const call::INTERRUPT,
      in("rdi") message.handle,
      in("rsi") message.argument,
      inout("rax") message.action,
      inout("rdx") message.value,
      inout("rcx") message.extra,
      options(nostack),
    );
  }
  message
}

pub fn finish(message: Call) -> ! {
  let _unexpected = invoke(message);
  stop()
}

pub fn stop() -> ! {
  // SAFETY: invalid input and unexpected terminal returns retire the task.
  // SAFETY REVIEW: owner=isolated process | bounds=no memory operands | lifetime=terminal fault | synchronization=no return
  unsafe { asm!("ud2", options(noreturn, nostack)) }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
  stop()
}
