//! x86-64 register and stack boundary for resumable userspace.

use core::arch::{asm, global_asm};
use core::marker::PhantomData;
use core::mem::{offset_of, size_of};

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::interrupts::scheduled::{
  FLAGS_OFFSET, INSTRUCTION_OFFSET, InvalidReturn, SCHEDULED_KERNEL_SAVE_BYTES, STACK_OFFSET,
  USER_CONTEXT_OFFSET, UserReturn, check_return, restrict_execution_controls,
};
use console_kernel::interrupts::{Address, KERNEL_DATA, USER_CODE, USER_DATA};

use super::super::{BootstrapProcessor, Trap, paging};

#[cfg(target_feature = "avx")]
compile_error!("native scheduling requires an SSE-only kernel build");

pub(super) struct RestrictedExecution {
  previous: u64,
  processor: PhantomData<*mut ()>,
}

#[must_use = "run on the bootstrap processor"]
pub(super) fn processor_controls() -> impl Effect<u64, Never, BootstrapProcessor> {
  |_: &mut BootstrapProcessor| read_processor_controls()
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this reads the bootstrap processor control register from kernel privilege"
  )
)]
fn read_processor_controls() -> Result<u64, Never> {
  let value: u64;

  // SAFETY: this code is running on the bootstrap processor at kernel privilege.
  // SAFETY REVIEW: owner=scheduled processor | bounds=one CR4 snapshot | lifetime=entry to restricted execution | synchronization=per-processor register read
  unsafe {
    asm!("mov {}, cr4", out(reg) value, options(nostack, preserves_flags));
  }

  Ok(value)
}

impl RestrictedExecution {
  #[must_use = "run on the bootstrap processor"]
  pub(super) fn acquire() -> impl Effect<Self, Never, BootstrapProcessor> {
    |_: &mut BootstrapProcessor| Self::restrict_on_processor()
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the scheduler owns the bootstrap processor while it holds this control register scope"
    )
  )]
  fn restrict_on_processor() -> Result<Self, Never> {
    let Ok(previous) = read_processor_controls();
    let Ok(restricted) = restrict_execution_controls(previous);

    // SAFETY: the configured kernel uses baseline floating-point registers and
    // the scheduler runs with the kernel's own page root between task turns.
    // SAFETY REVIEW: owner=scheduled processor | bounds=only the restricted execution control bits | lifetime=until control guard drops | synchronization=kernel page root active
    unsafe {
      asm!("mov cr4, {}", in(reg) restricted, options(nostack, preserves_flags));
    }

    Ok(Self {
      previous,
      processor: PhantomData,
    })
  }
}

impl Drop for RestrictedExecution {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the scheduling effect releases this scope on the processor where it acquired it"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: the scheduling effect owns this scope until the last turn
    // returns on the kernel page root. The previous value came from this core.
    // SAFETY REVIEW: owner=control guard | bounds=same CPU and saved CR4 | lifetime=after final user trap | synchronization=restore only on kernel page root
    unsafe {
      asm!("mov cr4, {}", in(reg) self.previous, options(nostack, preserves_flags));
    }
  }
}

#[derive(Default)]
#[repr(C)]
pub(super) struct Registers {
  pub(super) rax: u64,
  pub(super) rbx: u64,
  pub(super) rcx: u64,
  pub(super) rdx: u64,
  pub(super) rsi: u64,
  pub(super) rdi: u64,
  rbp: u64,
  r8: u64,
  r9: u64,
  r10: u64,
  r11: u64,
  r12: u64,
  pub(super) r13: u64,
  r14: u64,
  r15: u64,
}

#[cfg(feature = "native-session")]
impl Context {
  pub(super) fn supply(&mut self, entry: super::frame::Entry) -> Result<(), Never> {
    let registers = &mut self.registers;
    registers.rdi = entry.call.handle;
    registers.rsi = entry.call.argument;
    registers.rax = entry.call.action;
    registers.rdx = entry.call.value;
    registers.rcx = entry.call.extra;
    registers.r8 = entry.extension;
    Ok(())
  }

  pub(super) fn call(&self) -> Result<super::frame::Call, Never> {
    let registers = &self.registers;
    Ok(super::frame::Call {
      handle: registers.rdi,
      argument: registers.rsi,
      action: registers.rax,
      value: registers.rdx,
      extra: registers.rcx,
    })
  }

  pub(super) fn respond(&mut self, result: u64) -> Result<(), Never> {
    self.registers.rax = result;
    Ok(())
  }
}

#[repr(C, align(16))]
pub(super) struct Context {
  pub(super) registers: Registers,
  pub(super) instruction: u64,
  flags: u64,
  stack: u64,
  floating_point: FloatingPoint,
}

#[repr(C, align(16))]
struct FloatingPoint {
  control: [u8; 2],
  x87_state: [u8; 22],
  simd_control: [u8; 4],
  remaining: [u8; 484],
}

const _: () = {
  assert!(size_of::<Registers>() == 120);
  assert!(size_of::<FloatingPoint>() == 512);
  assert!(SCHEDULED_KERNEL_SAVE_BYTES == 512 + 16);
  assert!(offset_of!(FloatingPoint, simd_control) == 24);
  assert!(offset_of!(Context, registers) == 0);
  assert!(offset_of!(Context, instruction) == 120);
  assert!(offset_of!(Context, flags) == 128);
  assert!(offset_of!(Context, stack) == 136);
  assert!(offset_of!(Context, floating_point) == 144);
  assert!(size_of::<Context>() == 656);
  assert!(core::mem::align_of::<Context>() == 16);
};

impl Context {
  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) fn use_benchmark_stack(&mut self) -> Result<(), Never> {
    self.stack = paging::BENCHMARK_STACK_TOP;
    Ok(())
  }

  pub(super) fn initial(service_generation: u64) -> Result<Self, Never> {
    Ok(Self {
      registers: Registers {
        rsi: service_generation,
        ..Registers::default()
      },
      instruction: paging::CODE_ADDRESS,
      flags: 0x202,
      stack: paging::STACK_TOP,
      floating_point: FloatingPoint {
        control: 0x037f_u16.to_le_bytes(),
        x87_state: [0; 22],
        simd_control: 0x1f80_u32.to_le_bytes(),
        remaining: [0; 484],
      },
    })
  }

  pub(super) fn restore(
    &mut self,
    root: u64,
    trap_stack: Address,
  ) -> impl Effect<Trap, InvalidReturn, RestrictedExecution> {
    move |controls: &mut RestrictedExecution| self.resume_on_processor(root, trap_stack, controls)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this procedure validates the user return frame and owns the aligned context passed to the assembly boundary"
    )
  )]
  fn resume_on_processor(
    &mut self,
    root: u64,
    trap_stack: Address,
    _controls: &RestrictedExecution,
  ) -> Result<Trap, InvalidReturn> {
    check_return(UserReturn {
      instruction: self.instruction,
      stack: self.stack,
      flags: self.flags,
    })?;
    // SAFETY: the owner supplies a prepared supervisor/user root and the installed TSS stack.
    // The control scope is active on this core and the aligned context stays in supervisor
    // memory. System call and interrupt entry restore the kernel page root and register state.
    // SAFETY REVIEW: owner=dispatched task | bounds=aligned context and reserved trap stack | lifetime=one user turn | synchronization=exclusive context while processor guard is live
    let trap = unsafe { console_resume_user(root, trap_stack.0, self) };

    Ok(trap)
  }
}

// SAFETY REVIEW: owner=kernel image | bounds=one SysV64 resume entry and its declared context pointer | lifetime=image remains resident | synchronization=called with task mappings and control guard installed
unsafe extern "sysv64" {
  fn console_resume_user(root: u64, trap_stack: u64, context: &mut Context) -> Trap;
}

// SAFETY REVIEW: owner=scheduled processor | bounds=fixed register offsets and task stack | lifetime=one restore through trap return | synchronization=kernel root restored before Rust resumes
global_asm!(
  include_str!("context.S"),
  kernel_data = const KERNEL_DATA.0,
  user_code = const USER_CODE.0,
  user_data = const USER_DATA.0,
  scheduled_kernel_save_bytes = const SCHEDULED_KERNEL_SAVE_BYTES,
  general_register_words = const size_of::<Registers>() / size_of::<u64>(),
  general_register_bytes = const size_of::<Registers>(),
  instruction_offset = const INSTRUCTION_OFFSET,
  flags_offset = const FLAGS_OFFSET,
  stack_offset = const STACK_OFFSET,
  user_context_offset = const USER_CONTEXT_OFFSET,
);

#[cfg(feature = "native-hibernation")]
impl Context {
  pub(super) fn capture(
    &self,
    stack: &console_kernel::hibernation::Stack,
  ) -> Result<console_kernel::hibernation::Image, Never> {
    let r = &self.registers;
    let words = [
      r.rax,
      r.rbx,
      r.rcx,
      r.rdx,
      r.rsi,
      r.rdi,
      r.rbp,
      r.r8,
      r.r9,
      r.r10,
      r.r11,
      r.r12,
      r.r13,
      r.r14,
      r.r15,
      self.instruction,
      self.flags,
      self.stack,
    ];
    let fp = &self.floating_point;
    let mut floating = [0; 512];
    let bytes = fp
      .control
      .iter()
      .chain(&fp.x87_state)
      .chain(&fp.simd_control)
      .chain(&fp.remaining);

    for (out, byte) in floating.iter_mut().zip(bytes) {
      *out = *byte;
    }

    console_kernel::hibernation::Image::capture(words, floating, stack)
  }

  pub(super) fn from_image(
    restored: crate::virtio_block::recovery::hibernation::RestoredTask,
    page: &mut console_kernel::hibernation::Stack,
  ) -> Result<Self, Never> {
    let Ok(image) = restored.into_image();
    let Ok(
      [
        rax,
        rbx,
        rcx,
        rdx,
        rsi,
        rdi,
        rbp,
        r8,
        r9,
        r10,
        r11,
        r12,
        r13,
        r14,
        r15,
        instruction,
        flags,
        stack,
      ],
    ) = image.words();
    let [_, floating, pages @ ..] = &image.0;

    for (out, sector) in page.as_chunks_mut::<512>().0.iter_mut().zip(pages) {
      *out = *sector;
    }

    let Ok(mut context) = Self::initial(0);
    context.registers = Registers {
      rax,
      rbx,
      rcx,
      rdx,
      rsi,
      rdi,
      rbp,
      r8,
      r9,
      r10,
      r11,
      r12,
      r13,
      r14,
      r15,
    };
    context.instruction = instruction;
    context.stack = stack;
    context.flags = flags;
    let fp = &mut context.floating_point;
    let bytes = fp
      .control
      .iter_mut()
      .chain(&mut fp.x87_state)
      .chain(&mut fp.simd_control)
      .chain(&mut fp.remaining);

    for (out, byte) in bytes.zip(floating) {
      *out = *byte;
    }

    Ok(context)
  }
}
