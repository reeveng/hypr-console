//! The kernel's own tables, loaded, and where the processor arrives through them.
//!
//! `console_kernel::interrupts` says what the tables hold; this is the edge
//! that puts them in memory that is never freed, tells the processor where
//! they are, and is entered when it uses them. The tables come off the
//! kernel's heap and are leaked rather than kept in a `static`: they are
//! built once from addresses only known when the machine is up, and nothing
//! reads them again but the processor.
//!
//! Entry is assembly, because nothing the pinned compiler offers on stable is
//! an interrupt handler: `extern "x86-interrupt"` is still behind a feature
//! gate, and the tree does not move to nightly for one calling convention.
//! Every vector has a stub of the same size -- so the gates are filled by
//! multiplying rather than from a list of symbols -- and each stub evens out
//! the one difference between vectors, pushing the error code the processor
//! did not, then its own number, and joins the one path that saves every
//! register, the floating-point state included, and calls `dispatch`. A
//! naked function per vector would be the same instructions written through
//! a macro; one assembler loop writes them without one.
//!
//! Kernel breakpoints and timer ticks resume the interrupted code. User-mode
//! exits and page faults return to the task's kernel caller. While a scheduled
//! context is running, its timer interrupts and system calls save the user
//! context before returning to the scheduler. An unhandled fault says one line through the
//! serial port, without the heap, because the fault may have interrupted the
//! allocator, and answers failure at the exit port instead of leaving the
//! machine to reset on a third fault.

mod tables;
use core::arch::{asm, global_asm};
use core::fmt::Write;
use core::sync::atomic::{AtomicU64, Ordering};
pub(super) use tables::install;

use console_core_never::Never;

use console_kernel::interrupts::scheduled::{
  DOUBLE_FAULT, MACHINE_CHECK, NON_MASKABLE_INTERRUPT, SELECTOR_OFFSET, USER_CONTEXT_OFFSET,
};
use console_kernel::interrupts::{
  Address, Arrival, ExceptionReport, InterruptAction, KERNEL_CODE, KERNEL_DATA, TASK_STATE,
  USER_SYSCALL, Vector,
};

use crate::boot;
use crate::display;
use crate::serial::Serial;
use crate::timer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breakpoint {
  TakenOnce,
  Miscounted,
  RegistersChanged,
}

#[repr(C)]
pub struct Frame {
  vector: u64,
  error_code: u64,
  instruction: u64,
}

const _: () = {
  assert!(core::mem::size_of::<Frame>() == 24);
  assert!(core::mem::align_of::<Frame>() == 8);
  assert!(core::mem::offset_of!(Frame, vector) == 0);
  assert!(core::mem::offset_of!(Frame, error_code) == 8);
  assert!(core::mem::offset_of!(Frame, instruction) == 16);
};

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "an interrupt handler is entered by the processor, which hands it a stack frame and nothing else, so what it counts can only be where both it and the code it interrupted can reach"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  allow(
    explicit068_no_global_mutable_state,
    reason = "an interrupt handler is entered by the processor, which hands it a stack frame and nothing else, so what it counts can only be where both it and the code it interrupted can reach"
  )
)]
static BREAKPOINTS: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "native-task-scheduling")]
const SCHEDULED: u8 = 1;
#[cfg(not(feature = "native-task-scheduling"))]
const SCHEDULED: u8 = 0;

// SAFETY REVIEW: owner=interrupt entry | bounds=one stub per vector and explicit register save frame | lifetime=kernel text resident while gates installed | synchronization=per-CPU interrupt stack and return frame
global_asm!(
    ".balign 16",
    ".global CONSOLE_KERNEL_INTERRUPT_STUBS",
    "CONSOLE_KERNEL_INTERRUPT_STUBS:",
    ".set CONSOLE_KERNEL_VECTOR, 0",
    ".rept 256",
    ".balign 16",
    ".if (CONSOLE_KERNEL_VECTOR == 8) || ((CONSOLE_KERNEL_VECTOR >= 10) && (CONSOLE_KERNEL_VECTOR <= 14)) || (CONSOLE_KERNEL_VECTOR == 17) || (CONSOLE_KERNEL_VECTOR == 21) || (CONSOLE_KERNEL_VECTOR == 29) || (CONSOLE_KERNEL_VECTOR == 30)",
    ".else",
    "pushq $0",
    ".endif",
    "pushq $CONSOLE_KERNEL_VECTOR",
    "jmp CONSOLE_KERNEL_INTERRUPT_ENTRY",
    ".set CONSOLE_KERNEL_VECTOR, CONSOLE_KERNEL_VECTOR + 1",
    ".endr",
    ".balign 16",
    "CONSOLE_KERNEL_INTERRUPT_ENTRY:",
    "testb $3, {selector_offset}(%rsp)",
    "jz 1f",
    ".if {scheduled}",
    "cmpq ${double_fault}, (%rsp)",
    "je 1f",
    "cmpq ${non_maskable_interrupt}, (%rsp)",
    "je 1f",
    "cmpq ${machine_check}, (%rsp)",
    "je 1f",
    "cmpq $0, {user_context_offset}(%rsp)",
    "jne CONSOLE_USER_SCHEDULED",
    ".endif",
    "cmpq ${syscall}, (%rsp)",
    "je CONSOLE_USER_SYSCALL",
    "cmpq $14, (%rsp)",
    "je CONSOLE_USER_PAGE_FAULT",
    "1:",
    "pushq %r15",
    "pushq %r14",
    "pushq %r13",
    "pushq %r12",
    "pushq %r11",
    "pushq %r10",
    "pushq %r9",
    "pushq %r8",
    "pushq %rbp",
    "pushq %rdi",
    "pushq %rsi",
    "pushq %rdx",
    "pushq %rcx",
    "pushq %rbx",
    "pushq %rax",
    "leaq 120(%rsp), %rdi",
    "movq %rsp, %rbp",
    "subq $512, %rsp",
    "andq $-16, %rsp",
    "fxsave64 (%rsp)",
    "cld",
    "call {dispatch}",
    "fxrstor64 (%rsp)",
    "movq %rbp, %rsp",
    "popq %rax",
    "popq %rbx",
    "popq %rcx",
    "popq %rdx",
    "popq %rsi",
    "popq %rdi",
    "popq %rbp",
    "popq %r8",
    "popq %r9",
    "popq %r10",
    "popq %r11",
    "popq %r12",
    "popq %r13",
    "popq %r14",
    "popq %r15",
    "addq $16, %rsp",
    "iretq",
    dispatch = sym dispatch,
    selector_offset = const SELECTOR_OFFSET,
    user_context_offset = const USER_CONTEXT_OFFSET,
    double_fault = const DOUBLE_FAULT.0,
    non_maskable_interrupt = const NON_MASKABLE_INTERRUPT.0,
    machine_check = const MACHINE_CHECK.0,
    scheduled = const SCHEDULED,
    syscall = const USER_SYSCALL.0,
    options(att_syntax),
);

extern "sysv64" fn dispatch(frame: &Frame) {
  #[cfg(feature = "virtio-block-smoke")]
  match frame.vector {
    crate::virtio_block::INTERRUPT_NUMBER => {
      let Ok(()) = crate::virtio_block::LocalBlockStorage::run(crate::virtio_block::interrupt());
      return;
    }
    _ => {}
  }

  let Ok(()) = handle_arrival(frame);
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the boot breakpoint probe overwrites two registers after the assembly entry saves them"
  )
)]
fn handle_arrival(frame: &Frame) -> Result<(), Never> {
  let Ok(arrival) = Arrival::of(Vector(frame.vector));
  let Ok(action) = arrival.action();

  match action {
    InterruptAction::CountBreakpoint => {
      let _before = BREAKPOINTS.fetch_add(1, Ordering::SeqCst);

      // SAFETY: the interrupt entry has saved these registers. Clearing both
      // makes the boot check depend on the interrupt return restoring them.
      // SAFETY REVIEW: owner=breakpoint handler | bounds=saved EAX and XMM15 only | lifetime=until interrupt return | synchronization=entry stub saved both before dispatch
      unsafe {
        asm!(
          "mov eax, 0",
          "pxor xmm15, xmm15",
          out("eax") _,
          out("xmm15") _,
          options(nomem, nostack, preserves_flags),
        )
      };
    }
    InterruptAction::CountTick => {
      let Ok(()) = timer::LocalInterruptTimer::run(timer::tick());
    }
    InterruptAction::Resume => {}
    InterruptAction::Stop => fatal(frame),
  }

  Ok(())
}

fn fatal(frame: &Frame) -> ! {
  let Ok(accessed) = last_page_fault();
  let fault = ExceptionReport {
    vector: Vector(frame.vector),
    instruction: Address(frame.instruction),
    error_code: frame.error_code,
    accessed,
  };
  let mut serial = Serial;

  let Ok(()) = display::FirmwareDisplay::run(display::write_without_waiting(format_args!(
    "console-kernel: {fault}\n"
  )));
  let Ok(()) = match write!(serial, "console-kernel: {fault}\r\n") {
    Ok(()) | Err(core::fmt::Error) => Ok::<(), Never>(()),
  };

  boot::exit(boot::FAILURE)
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the exception handler reads the fault address from privileged register CR2"
  )
)]
fn last_page_fault() -> Result<Address, Never> {
  let accessed: u64;

  // SAFETY: reading CR2 is allowed at the privilege the kernel runs at and changes nothing; it holds the address of the last page fault, or zero before the first.
  // SAFETY REVIEW: owner=faulting CPU | bounds=one CR2 snapshot | lifetime=fatal exception report | synchronization=local register read
  unsafe { asm!("mov {}, cr2", out(reg) accessed, options(nomem, nostack, preserves_flags)) };

  Ok(Address(accessed))
}

impl tables::Processor for crate::userspace::BootstrapProcessor {
  fn first_stub(&self) -> Result<Address, Never> {
    first_stub()
  }

  fn activate(&mut self, prepared: tables::Prepared) -> Result<(), Never> {
    let Ok([segments, gates]) = prepared.pointers();
    let Ok(()) = load_segments(&segments);
    load_gates(&gates)
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the interrupt stub base is a linker symbol read through RIP-relative assembly"
  )
)]
fn first_stub() -> Result<Address, Never> {
  let stub: u64;

  // SAFETY: the symbol is the first interrupt stub, assembled above into this program's own text, and `lea` only computes where it is.
  // SAFETY REVIEW: owner=kernel text | bounds=first interrupt stub address | lifetime=while IDT targets this image | synchronization=RIP-relative address calculation only
  unsafe {
    asm!("lea {}, [rip + CONSOLE_KERNEL_INTERRUPT_STUBS]", out(reg) stub, options(nomem, nostack, preserves_flags))
  };

  Ok(Address(stub))
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "loading the validated GDT and task-state selector requires privileged x86 instructions"
  )
)]
fn load_segments(pointer: &[u8; 10]) -> Result<(), Never> {
  // SAFETY: `pointer` names a leaked table whose second and third entries are flat long-mode code and data and whose fourth is a leaked task state, interrupts are masked, and the far return lands on the next instruction in the same code under the new selector.
  // SAFETY REVIEW: owner=local CPU | bounds=10-byte descriptor pointer and GDT selectors | lifetime=permanent GDT and task state | synchronization=interrupts masked across segment reload
  unsafe {
    asm!(
        "lgdt [{pointer}]",
        "push {code}",
        "lea {scratch}, [rip + 2f]",
        "push {scratch}",
        "retfq",
        "2:",
        "mov ds, {data:x}",
        "mov es, {data:x}",
        "mov fs, {data:x}",
        "mov gs, {data:x}",
        "mov ss, {data:x}",
        "ltr {task:x}",
        pointer = in(reg) pointer.as_ptr(),
        code = in(reg) u64::from(KERNEL_CODE.0),
        data = in(reg) KERNEL_DATA.0,
        task = in(reg) TASK_STATE.0,
        scratch = out(reg) _,
    )
  };

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "LIDT installs the verified table of addressable handlers before interrupts are enabled"
  )
)]
fn load_gates(pointer: &[u8; 10]) -> Result<(), Never> {
  // SAFETY: `pointer` names a leaked table of one gate per vector, each into a stub assembled above, reached through the code selector that was just loaded.
  // SAFETY REVIEW: owner=local CPU | bounds=10-byte pointer to all 256 gates | lifetime=permanent IDT | synchronization=interrupts masked after segment installation
  unsafe {
    asm!("lidt [{}]", in(reg) pointer.as_ptr(), options(readonly, nostack, preserves_flags))
  };

  Ok(())
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the boot trap self-test invokes the installed breakpoint gate with INT3"
  )
)]
pub fn breakpoint() -> Result<Breakpoint, Never> {
  const SENTINEL: u64 = 0x1357_9bdf_2468_ace0;
  let before = BREAKPOINTS.load(Ordering::SeqCst);
  let integer: u64;
  let xmm_mask: u32;

  // SAFETY: the installed breakpoint gate resumes at the next instruction.
  // The declared outputs cover the seeded registers and the comparison scratch.
  // SAFETY REVIEW: owner=boot trap test | bounds=declared integer and SIMD clobbers | lifetime=until breakpoint return | synchronization=installed synchronous INT3 gate
  unsafe {
    asm!(
      "pcmpeqb xmm15, xmm15",
      "int3",
      "pcmpeqb xmm14, xmm14",
      "pcmpeqb xmm15, xmm14",
      "pmovmskb {mask:e}, xmm15",
      inout("rax") SENTINEL => integer,
      out("xmm14") _,
      out("xmm15") _,
      mask = lateout(reg) xmm_mask,
    )
  };

  let after = BREAKPOINTS.load(Ordering::SeqCst);

  Ok(match after.checked_sub(before) {
    Some(1) => match (integer, xmm_mask) {
      (SENTINEL, 0xffff) => Breakpoint::TakenOnce,
      _changed => Breakpoint::RegistersChanged,
    },
    Some(_) | None => Breakpoint::Miscounted,
  })
}
