//! Isolated ring-3 programs on the boot processor. The renderer and browser
//! enter for one invocation. The native scheduling experiment also saves and
//! resumes user contexts across timer interrupts and system calls. Both
//! paths use the kernel trap stack and restore the kernel continuation.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsSubtract;
pub(super) mod document;
mod paging;
#[cfg(feature = "native-task-scheduling")]
pub(super) mod scheduled;

use console_core_computer_concepts::Equality;
use core::arch::global_asm;
use core::fmt;

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::handles::{
  Boot, ByteCount, CreatedProcess, HandleError, HandleValue, Kernel, MappingAccess, ProcessId,
  Right, Rights, Share,
};
use console_kernel::interrupts::{Address, KERNEL_DATA, USER_CODE, USER_DATA, USER_SYSCALL};

pub(super) use paging::IdentityMappedFrames;
pub use paging::Reserved;
#[cfg(feature = "installed-generation")]
pub(super) use paging::validate_controls;
use paging::{
  CODE_ADDRESS, FRAME_ADDRESS, FRAME_ALIAS, PagingError, PreparedEntry, STACK_TOP, Task, UserCall,
};

pub use console_kernel::interrupts::scheduled::RETURN_CONTEXT_BYTES;
use console_kernel::interrupts::scheduled::{
  KERNEL_PAGE_TABLE_OFFSET, KERNEL_STACK_OFFSET, SCHEDULED_KERNEL_SAVE_BYTES,
  USER_EXECUTION_CONTROL_MASK,
};

const RENDERED: u64 = 42;
const READ: u64 = 43;
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the frame width is a Rust array length used by the display and the built-in assembly test"
  )
)]
pub const FRAME_WIDTH: usize = 32;
const PIXELS_PER_COLOR: u32 = 256;
const COLORS: [u32; 4] = [0x0020_2020, 0x0060_6060, 0x00a0_a0a0, 0x00e0_e0e0];
const USER_READ_PROTECTION: u64 = 0b101;
const USER_WRITE_PROTECTION: u64 = 0b111;
const USER_PAGE_ABSENT: u64 = 0b100;
const USER_EXECUTE_PROTECTION: u64 = 0b1_0101;
const REGISTER_SENTINEL: u64 = 0x1357_9bdf_2468_ace0;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Trap {
  reason: u64,
  value: u64,
}

pub(super) trait UserExecution {
  fn prepare(&mut self, memory: &mut Reserved) -> Result<(), PagingError>;

  fn enter(
    &mut self,
    entry: PreparedEntry,
    observed: Option<&mut [u64; 3]>,
  ) -> Result<Trap, Never>;
}

pub(super) struct BootstrapProcessor;

impl BootstrapProcessor {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

pub(super) fn calculate<Processor: UserExecution>(
  memory: &mut Reserved,
  stack: Address,
  program: &[u8],
  request: [u8; 8],
) -> impl Effect<Option<f64>, PagingError, Processor> {
  move |processor: &mut Processor| {
    let call = UserCall {
      stack: stack.0,
      argument: u64::from_le_bytes(request),
    };
    let trap = memory.browser.enter(program, call).run(processor)?;
    let answer = f64::from_bits(trap.value);

    Ok(match (trap.reason, answer.is_finite()) {
      (0, true) => Some(answer),
      _ => None,
    })
  }
}

const _: () = {
  assert!(core::mem::size_of::<Trap>() == 16);
  assert!(core::mem::align_of::<Trap>() == 8);
  assert!(core::mem::offset_of!(Trap, reason) == 0);
  assert!(core::mem::offset_of!(Trap, value) == 8);
};

enum Program {
  RegisterProbe,
  Renderer,
  Browser,
  Probe(Probe),
}

enum Probe {
  ReadSupervisor,
  WriteByte,
  ExecuteStack,
  ReadZero,
}

#[derive(Debug)]
pub enum Error {
  Paging(PagingError),
  Handle(HandleError),
  UnexpectedMapping,
  InvalidProgram,
  RegisterProbe(TrapKind),
  Renderer(u64, u64),
  Browser(u64, u64),
  SupervisorAccess(u64, u64),
  FrameWrite(u64, u64),
  CodeWrite(u64, u64),
  StackExecute(u64, u64),
  RevokedMapping {
    expected: u64,
    reason: u64,
    value: u64,
  },
  FrameOwner(u64, u64),
  FrameContent,
  FrameReuse(u64, u64),
}

#[derive(Debug)]
pub enum TrapKind {
  Syscall,
  PageFault,
}

impl fmt::Display for Error {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Paging(error) => write!(to, "{error}"),
      Self::Handle(error) => write!(to, "{error}"),
      Self::UnexpectedMapping => {
        to.write_str("the frame mapping authorization returned an unexpected result")
      }
      Self::InvalidProgram => to.write_str("the user program has invalid code boundaries"),
      Self::RegisterProbe(..)
      | Self::Renderer(..)
      | Self::Browser(..)
      | Self::SupervisorAccess(..)
      | Self::FrameWrite(..)
      | Self::CodeWrite(..)
      | Self::StackExecute(..)
      | Self::RevokedMapping { .. }
      | Self::FrameOwner(..)
      | Self::FrameContent
      | Self::FrameReuse(..) => self.write_task_error(to),
    }
  }
}

impl Error {
  fn write_task_error(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::RegisterProbe(kind) => write!(to, "{kind:?} register round trip failed"),
      Self::Renderer(reason, value) => write!(to, "renderer exit: {reason:#x}, {value:#x}"),
      Self::Browser(reason, value) => write!(to, "browser exit: {reason:#x}, {value:#x}"),
      Self::SupervisorAccess(reason, value) => {
        write!(to, "supervisor read probe: {reason:#x}, {value:#x}")
      }
      Self::Paging(..)
      | Self::Handle(..)
      | Self::UnexpectedMapping
      | Self::InvalidProgram
      | Self::FrameWrite(..)
      | Self::CodeWrite(..)
      | Self::StackExecute(..)
      | Self::RevokedMapping { .. }
      | Self::FrameOwner(..)
      | Self::FrameContent
      | Self::FrameReuse(..) => self.write_protection_error(to),
    }
  }
}

impl Error {
  fn write_protection_error(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::FrameWrite(reason, value) => {
        write!(to, "read-only frame probe: {reason:#x}, {value:#x}")
      }
      Self::CodeWrite(reason, value) => {
        write!(to, "read-only code probe: {reason:#x}, {value:#x}")
      }
      Self::StackExecute(reason, value) => {
        write!(to, "non-executable stack probe: {reason:#x}, {value:#x}")
      }
      Self::RevokedMapping {
        expected,
        reason,
        value,
      } => {
        write!(
          to,
          "revoked frame probe at {expected:#x}: {reason:#x}, {value:#x}"
        )
      }
      Self::Paging(..)
      | Self::Handle(..)
      | Self::UnexpectedMapping
      | Self::InvalidProgram
      | Self::RegisterProbe(..)
      | Self::Renderer(..)
      | Self::Browser(..)
      | Self::SupervisorAccess(..)
      | Self::FrameOwner(..)
      | Self::FrameContent
      | Self::FrameReuse(..) => self.write_frame_error(to),
    }
  }
}

impl Error {
  fn write_frame_error(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::FrameOwner(reason, value) => {
        write!(to, "frame owner after revocation: {reason:#x}, {value:#x}")
      }
      Self::FrameContent => to.write_str("the shared frame contains unexpected pixels"),
      Self::FrameReuse(reason, value) => write!(to, "frame reuse probe: {reason:#x}, {value:#x}"),
      Self::Paging(..)
      | Self::Handle(..)
      | Self::UnexpectedMapping
      | Self::InvalidProgram
      | Self::RegisterProbe(..)
      | Self::Renderer(..)
      | Self::Browser(..)
      | Self::SupervisorAccess(..)
      | Self::FrameWrite(..)
      | Self::CodeWrite(..)
      | Self::StackExecute(..)
      | Self::RevokedMapping { .. } => Err(fmt::Error),
    }
  }
}

impl From<PagingError> for Error {
  fn from(error: PagingError) -> Self {
    Self::Paging(error)
  }
}

impl From<HandleError> for Error {
  fn from(error: HandleError) -> Self {
    Self::Handle(error)
  }
}

// SAFETY REVIEW: owner=kernel image | bounds=SysV64 entry and paired program labels | lifetime=resident code for whole boot | synchronization=only the current processor enters with prepared mappings
unsafe extern "sysv64" {
  fn console_enter_user(
    root: u64,
    program: u64,
    stack: u64,
    trap_stack: u64,
    argument: u64,
  ) -> Trap;

  fn console_probe_user(
    root: u64,
    program: u64,
    stack: u64,
    trap_stack: u64,
    argument: u64,
    observed: &mut [u64; 3],
  ) -> Trap;

  static register_probe_start: u8;
  static register_probe_end: u8;
  static renderer_start: u8;
  static renderer_end: u8;
  static browser_start: u8;
  static browser_end: u8;
  static supervisor_read_start: u8;
  static supervisor_read_end: u8;
  static write_byte_start: u8;
  static write_byte_end: u8;
  static execute_stack_start: u8;
  static execute_stack_end: u8;
  static read_zero_start: u8;
  static read_zero_end: u8;
}

// SAFETY REVIEW: owner=processor privilege boundary | bounds=fixed register save area and reserved trap stack | lifetime=through trap and return | synchronization=restore kernel CR3 before returning to Rust
global_asm!(
  ".global console_probe_user",
  "console_probe_user:",
  "push r12",
  "sub rsp, 16",
  "mov [rsp], r9",
  "movabs r12, {register_sentinel}",
  "pcmpeqb xmm15, xmm15",
  "call console_enter_user",
  "mov rcx, [rsp]",
  "mov [rcx], r12",
  "movdqu [rcx + 8], xmm15",
  "add rsp, 16",
  "pop r12",
  "ret",
  ".global console_enter_user",
  "console_enter_user:",
  "push rbp",
  "push rbx",
  "push r12",
  "push r13",
  "push r14",
  "push r15",
  "pushfq",
  "cli",
  "mov rax, cr4",
  "push rax",
  "and rax, {user_cr4_mask}",
  "mov cr4, rax",
  "sub rsp, 520",
  "fxsave64 [rsp]",
  "fxrstor64 [rip + clean_fx_state]",
  "mov [rcx], rsp",
  "mov rax, cr3",
  "mov [rcx + 8], rax",
  "mov qword ptr [rcx + 16], 0",
  "mov cr3, rdi",
  "push {user_data}",
  "push rdx",
  "push 2",
  "push {user_code}",
  "push rsi",
  "mov rdi, r8",
  "xor eax, eax",
  "xor ebx, ebx",
  "xor ecx, ecx",
  "xor edx, edx",
  "xor esi, esi",
  "xor ebp, ebp",
  "xor r8d, r8d",
  "xor r9d, r9d",
  "xor r10d, r10d",
  "xor r11d, r11d",
  "xor r12d, r12d",
  "xor r13d, r13d",
  "xor r14d, r14d",
  "xor r15d, r15d",
  "iretq",
  ".global CONSOLE_USER_SYSCALL",
  "CONSOLE_USER_SYSCALL:",
  "mov rdx, rdi",
  "test rax, rax",
  "jz CONSOLE_RESTORE_KERNEL",
  "mov rdx, rax",
  "mov rax, -1",
  "jmp CONSOLE_RESTORE_KERNEL",
  ".global CONSOLE_RESTORE_SCHEDULED_KERNEL",
  "CONSOLE_RESTORE_SCHEDULED_KERNEL:",
  "cld",
  "mov rcx, [rsp + {kernel_page_table_offset}]",
  "mov cr3, rcx",
  "mov rsp, [rsp + {kernel_stack_offset}]",
  "fxrstor64 [rsp]",
  "add rsp, {scheduled_kernel_save_bytes}",
  "jmp restore_kernel_segments",
  ".global CONSOLE_USER_PAGE_FAULT",
  "CONSOLE_USER_PAGE_FAULT:",
  "mov rax, [rsp + 8]",
  "mov rdx, cr2",
  ".global CONSOLE_RESTORE_KERNEL",
  "CONSOLE_RESTORE_KERNEL:",
  "cld",
  "mov rcx, [rsp + {kernel_page_table_offset}]",
  "mov cr3, rcx",
  "mov rsp, [rsp + {kernel_stack_offset}]",
  "fxrstor64 [rsp]",
  "add rsp, 520",
  "pop rcx",
  "mov cr4, rcx",
  "restore_kernel_segments:",
  "mov cx, {kernel_data}",
  "mov ss, cx",
  "mov ds, cx",
  "mov es, cx",
  "popfq",
  "pop r15",
  "pop r14",
  "pop r13",
  "pop r12",
  "pop rbx",
  "pop rbp",
  "ret",
  ".balign 16",
  "clean_fx_state:",
  ".short 0x037f",
  ".zero 22",
  ".long 0x1f80",
  ".zero 484",
  ".global register_probe_start, register_probe_end",
  "register_probe_start:",
  "test r12, r12",
  "jnz 5f",
  "pxor xmm14, xmm14",
  "pcmpeqb xmm14, xmm15",
  "pmovmskb eax, xmm14",
  "cmp eax, 0xffff",
  "jne 5f",
  "xor r12d, r12d",
  "pxor xmm15, xmm15",
  "test rdi, rdi",
  "jz 4f",
  "mov edi, [rdi]",
  "4:",
  "xor eax, eax",
  "int {syscall}",
  "5:",
  "mov eax, 1",
  "int {syscall}",
  "register_probe_end:",
  ".global renderer_start, renderer_end",
  "renderer_start:",
  "push {rendered}",
  "mov ecx, {band}",
  "mov eax, {first}",
  "rep stosd",
  "mov ecx, {band}",
  "mov eax, {second}",
  "rep stosd",
  "mov ecx, {band}",
  "mov eax, {third}",
  "rep stosd",
  "mov ecx, {band}",
  "mov eax, {fourth}",
  "rep stosd",
  "pop rdi",
  "xor eax, eax",
  "int {syscall}",
  "renderer_end:",
  ".global browser_start, browser_end",
  "browser_start:",
  "xor eax, eax",
  "cmp dword ptr [rdi], {first}",
  "jne 2f",
  "cmp dword ptr [rdi + {band_bytes}], {second}",
  "jne 2f",
  "cmp dword ptr [rdi + 2 * {band_bytes}], {third}",
  "jne 2f",
  "cmp dword ptr [rdi + 3 * {band_bytes}], {fourth}",
  "jne 2f",
  "mov edi, {read}",
  "int {syscall}",
  "2:",
  "xor edi, edi",
  "int {syscall}",
  "browser_end:",
  ".global supervisor_read_start, supervisor_read_end",
  "supervisor_read_start:",
  "mov edi, [rdi]",
  "xor eax, eax",
  "int {syscall}",
  "supervisor_read_end:",
  ".global write_byte_start, write_byte_end",
  "write_byte_start:",
  "mov byte ptr [rdi], 0",
  "xor eax, eax",
  "int {syscall}",
  "write_byte_end:",
  ".global execute_stack_start, execute_stack_end",
  "execute_stack_start:",
  "push 0xc3",
  "jmp rsp",
  "execute_stack_end:",
  ".global read_zero_start, read_zero_end",
  "read_zero_start:",
  "xor eax, eax",
  "mov ecx, 1024",
  "repe scasd",
  "jne 3f",
  "mov edi, {read}",
  "int {syscall}",
  "3:",
  "xor edi, edi",
  "int {syscall}",
  "read_zero_end:",
  kernel_page_table_offset = const KERNEL_PAGE_TABLE_OFFSET,
  kernel_stack_offset = const KERNEL_STACK_OFFSET,
  user_cr4_mask = const USER_EXECUTION_CONTROL_MASK,
  scheduled_kernel_save_bytes = const SCHEDULED_KERNEL_SAVE_BYTES,
  register_sentinel = const REGISTER_SENTINEL,
  kernel_data = const KERNEL_DATA.0,
  user_code = const USER_CODE.0,
  user_data = const USER_DATA.0,
  syscall = const USER_SYSCALL.0,
  rendered = const RENDERED,
  read = const READ,
  band = const PIXELS_PER_COLOR,
  band_bytes = const {
    let Ok(value) = WithinLimits(PIXELS_PER_COLOR).multiply(4);
    value
  },
  first = const COLORS[0],
  second = const COLORS[1],
  third = const COLORS[2],
  fourth = const COLORS[3],
);

impl Program {
  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the linker-delimited program extent is a Rust slice length"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the assembly publishes two labels bounding initialized bytes in the resident image"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit096_no_unchecked_memory",
    expect(
      explicit096_no_unchecked_memory,
      reason = "each pair of linker labels bounds one built-in program and the start-to-end subtraction is checked"
    )
  )]
  fn bytes(self) -> Result<&'static [u8], Error> {
    let (start, end) = match self {
      Self::RegisterProbe => (
        &raw const register_probe_start,
        &raw const register_probe_end,
      ),
      Self::Renderer => (&raw const renderer_start, &raw const renderer_end),
      Self::Browser => (&raw const browser_start, &raw const browser_end),
      Self::Probe(probe) => {
        let Ok(bounds) = probe.bounds();
        bounds
      }
    };
    let length = end
      .addr()
      .checked_sub(start.addr())
      .ok_or(Error::InvalidProgram)?;

    // SAFETY: each start and end label delimits the bytes of its position-independent program in the resident kernel image.
    // SAFETY REVIEW: owner=built-in program loader | bounds=initialized bytes between each start and end label | lifetime=kernel image lifetime | synchronization=immutable text copied before dispatch
    let code = unsafe {
      core::slice::from_raw_parts(
        core::ptr::with_exposed_provenance(start.expose_provenance()),
        length,
      )
    };

    Ok(code)
  }
}

impl Probe {
  fn bounds(self) -> Result<(*const u8, *const u8), Never> {
    Ok(match self {
      Self::ReadSupervisor => (
        &raw const supervisor_read_start,
        &raw const supervisor_read_end,
      ),
      Self::WriteByte => (&raw const write_byte_start, &raw const write_byte_end),
      Self::ExecuteStack => (&raw const execute_stack_start, &raw const execute_stack_end),
      Self::ReadZero => (&raw const read_zero_start, &raw const read_zero_end),
    })
  }
}

fn lend_frame(
  kernel: &mut Kernel,
  owner: ProcessId,
  source: HandleValue,
  receiver: &CreatedProcess,
) -> Result<HandleValue, HandleError> {
  let Ok(readable) = Rights::from_rights(&[Right::Read]);
  kernel.share(
    owner,
    Share {
      source,
      target: receiver.process,
      rights: readable,
    },
  )
}

fn expect_unmapped(
  kernel: &mut Kernel,
  task: &mut Task<'_>,
  frame: HandleValue,
  reason: HandleError,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  match kernel.authorize_mapping(task.id, frame, MappingAccess::Read) {
    Err(actual) => match Equality::from(actual == reason) {
      Equality::Equal => {}
      Equality::Unequal => return Err(Error::UnexpectedMapping),
    },
    Ok(_granted) => return Err(Error::UnexpectedMapping),
  }

  check_unmapped_trap(task, processor)
}

fn check_unmapped_trap(
  task: &mut Task<'_>,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let read = Program::Browser.bytes()?;

  for address in [FRAME_ADDRESS, FRAME_ALIAS] {
    let entry = task.space.enter(
      read,
      UserCall {
        stack: task.stack,
        argument: address,
      },
    );
    let trap = entry.run(processor)?;

    match Equality::from(
      trap
        == (Trap {
          reason: USER_PAGE_ABSENT,
          value: address,
        }),
    ) {
      Equality::Equal => {}
      Equality::Unequal => {
        return Err(Error::RevokedMapping {
          expected: address,
          reason: trap.reason,
          value: trap.value,
        });
      }
    }
  }

  Ok(())
}

fn expect_frame_read(
  kernel: &mut Kernel,
  task: &mut Task<'_>,
  frame: HandleValue,
  (program, address): (&[u8], u64),
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let entry = task.enter_mapped(kernel, (frame, MappingAccess::Read), program, address);
  let trap = entry.run(processor)?;

  match trap {
    Trap {
      reason: 0,
      value: READ,
    } => Ok(()),
    Trap { reason, value } => Err(Error::Browser(reason, value)),
  }
}

pub(super) fn check<Processor: UserExecution>(
  memory: &mut Reserved,
  stack: Address,
) -> impl Effect<(), Error, Processor> {
  move |processor: &mut Processor| check_on_processor(memory, stack, processor)
}

fn check_on_processor(
  memory: &mut Reserved,
  stack: Address,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  memory.prepare().run(processor)?;
  prepare_processes(memory, stack, processor)
}

fn prepare_processes(
  memory: &mut Reserved,
  stack: Address,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let Ok(physical) = memory.frame.identity_address();
  check_registers(&mut memory.renderer, stack, physical, processor)?;
  let Boot {
    mut kernel,
    root,
    root_job,
    executable_resource: _,
  } = Kernel::boot_with_memory_backing(ByteCount(262_144), ByteCount(0), 0)?;
  let browser_process = kernel.create_process(root, root_job)?;
  exercise_mappings(
    memory,
    (stack, processor, physical),
    &mut kernel,
    root,
    browser_process,
  )?;

  let next = kernel.create_process(root, root_job)?;
  let Ok(renderer) = Task::new(next.id, &mut memory.renderer, stack, &memory.frame);
  let Ok(()) = memory.frame.scrub();

  check_frame_reuse(&mut memory.frame, processor, kernel, renderer, next)
}

fn exercise_mappings(
  memory: &mut Reserved,
  (stack, processor, physical): (Address, &mut impl UserExecution, u64),
  kernel: &mut Kernel,
  root: ProcessId,
  browser_process: CreatedProcess,
) -> Result<(), Error> {
  let Ok(mut renderer) = Task::new(root, &mut memory.renderer, stack, &memory.frame);
  let Ok(mut browser) = Task::new(
    browser_process.id,
    &mut memory.browser,
    stack,
    &memory.frame,
  );
  let Ok(()) = memory.frame.scrub();
  let source = memory.frame.register(kernel, root)?;
  let borrowed = lend_frame(kernel, root, source, &browser_process)?;
  render_frame(kernel, &mut renderer, source, processor)?;
  check_permissions(
    kernel,
    (&mut renderer, &mut browser),
    borrowed,
    Address(physical),
    processor,
  )?;
  check_revocation(
    kernel,
    (&mut renderer, &mut browser),
    &browser_process,
    FrameHandles { source, borrowed },
    processor,
  )?;
  Ok(())
}

fn check_frame_reuse(
  frame: &mut paging::Frame,
  processor: &mut impl UserExecution,
  mut kernel: Kernel,
  mut renderer: Task<'_>,
  next: CreatedProcess,
) -> Result<(), Error> {
  let reused = frame.register(&mut kernel, next.id)?;
  let zero = Program::Probe(Probe::ReadZero).bytes()?;
  let entry = renderer.enter_mapped(
    &mut kernel,
    (reused, MappingAccess::Read),
    zero,
    FRAME_ADDRESS,
  );
  let trap = entry.run(processor)?;

  match trap {
    Trap {
      reason: 0,
      value: READ,
    } => {}
    Trap { reason, value } => return Err(Error::FrameReuse(reason, value)),
  }

  verify_pixels(frame, processor, kernel, renderer, (next, reused))
}

fn verify_pixels(
  frame: &mut paging::Frame,
  processor: &mut impl UserExecution,
  mut kernel: Kernel,
  mut renderer: Task<'_>,
  (next, reused): (CreatedProcess, HandleValue),
) -> Result<(), Error> {
  render_frame(&mut kernel, &mut renderer, reused, processor)?;
  kernel.close(next.id, reused)?;
  kernel.exit(next.id)?;

  let Ok(pixels) = frame.pixels();

  match Equality::from(
    pixels
      .as_chunks::<256>()
      .0
      .iter()
      .zip(COLORS)
      .all(|(row, color)| row.iter().all(|pixel| *pixel == color)),
  ) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Error::FrameContent),
  }
}

fn check_registers(
  space: &mut paging::AddressSpace,
  stack: Address,
  physical: u64,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let probe = Program::RegisterProbe.bytes()?;

  for (kind, expected) in [
    (
      TrapKind::Syscall,
      Trap {
        reason: 0,
        value: 0,
      },
    ),
    (
      TrapKind::PageFault,
      Trap {
        reason: USER_READ_PROTECTION,
        value: physical,
      },
    ),
  ] {
    let mut observed = [0; 3];
    let entry = space.probe(
      probe,
      UserCall {
        stack: stack.0,
        argument: expected.value,
      },
      &mut observed,
    );
    let actual = entry.run(processor)?;

    match (Equality::from(actual == expected), observed) {
      (Equality::Equal, [REGISTER_SENTINEL, u64::MAX, u64::MAX]) => {}
      _changed => return Err(Error::RegisterProbe(kind)),
    }
  }

  Ok(())
}

fn render_frame(
  kernel: &mut Kernel,
  renderer: &mut Task<'_>,
  frame: HandleValue,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let program = Program::Renderer.bytes()?;
  let entry = renderer.enter_mapped(
    kernel,
    (frame, MappingAccess::Write),
    program,
    FRAME_ADDRESS,
  );
  let trap = entry.run(processor)?;

  match trap {
    Trap {
      reason: 0,
      value: RENDERED,
    } => Ok(()),
    Trap { reason, value } => Err(Error::Renderer(reason, value)),
  }
}

fn check_permissions(
  kernel: &mut Kernel,
  (renderer, browser): (&mut Task<'_>, &mut Task<'_>),
  borrowed: HandleValue,
  physical: Address,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let supervisor =
    run_supervisor_read(kernel, (renderer, browser), borrowed, physical, processor)?;

  match Equality::from(
    supervisor
      == (Trap {
        reason: USER_READ_PROTECTION,
        value: physical.0,
      }),
  ) {
    Equality::Equal => {}
    Equality::Unequal => {
      return Err(Error::SupervisorAccess(supervisor.reason, supervisor.value));
    }
  }

  check_frame_write(kernel, browser, borrowed, processor)
}

fn check_frame_write(
  kernel: &mut Kernel,
  browser: &mut Task<'_>,
  borrowed: HandleValue,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let (write_byte, frame_write) = try_frame_write(kernel, browser, borrowed, processor)?;

  match frame_write {
    Trap {
      reason: USER_WRITE_PROTECTION,
      value: FRAME_ADDRESS,
    } => {}
    Trap { reason, value } => return Err(Error::FrameWrite(reason, value)),
  }

  check_code_write(browser, processor, write_byte)
}

fn run_supervisor_read(
  kernel: &mut Kernel,
  (renderer, browser): (&mut Task<'_>, &mut Task<'_>),
  borrowed: HandleValue,
  physical: Address,
  processor: &mut impl UserExecution,
) -> Result<Trap, Error> {
  let read_supervisor = check_supervisor_read(kernel, browser, borrowed, processor)?;
  let supervisor_read = renderer.space.enter(
    read_supervisor,
    UserCall {
      stack: renderer.stack,
      argument: physical.0,
    },
  );
  let supervisor = supervisor_read.run(processor)?;
  Ok(supervisor)
}

fn try_frame_write(
  kernel: &mut Kernel,
  browser: &mut Task<'_>,
  borrowed: HandleValue,
  processor: &mut impl UserExecution,
) -> Result<(&'static [u8], Trap), Error> {
  let write_byte = Program::Probe(Probe::WriteByte).bytes()?;
  let frame_write_entry = browser.enter_mapped(
    kernel,
    (borrowed, MappingAccess::Read),
    write_byte,
    FRAME_ADDRESS,
  );
  let frame_write = frame_write_entry.run(processor)?;
  Ok((write_byte, frame_write))
}

fn check_supervisor_read(
  kernel: &mut Kernel,
  browser: &mut Task<'_>,
  borrowed: HandleValue,
  processor: &mut impl UserExecution,
) -> Result<&'static [u8], Error> {
  let read = Program::Browser.bytes()?;

  for address in [FRAME_ADDRESS, FRAME_ALIAS] {
    expect_frame_read(kernel, browser, borrowed, (read, address), processor)?;
  }

  let read_supervisor = check_write_denial(kernel, browser, borrowed)?;
  Ok(read_supervisor)
}

fn check_code_write(
  browser: &mut Task<'_>,
  processor: &mut impl UserExecution,
  write_byte: &[u8],
) -> Result<(), Error> {
  let code_write_entry = browser.space.enter(
    write_byte,
    UserCall {
      stack: browser.stack,
      argument: CODE_ADDRESS,
    },
  );
  let code_write = code_write_entry.run(processor)?;

  match code_write {
    Trap {
      reason: USER_WRITE_PROTECTION,
      value: CODE_ADDRESS,
    } => {}
    Trap { reason, value } => return Err(Error::CodeWrite(reason, value)),
  }

  check_stack_execution(browser, processor)
}

fn check_stack_execution(
  browser: &mut Task<'_>,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let execute = Program::Probe(Probe::ExecuteStack).bytes()?;
  let stack_execution = browser.space.enter(
    execute,
    UserCall {
      stack: browser.stack,
      argument: 0,
    },
  );
  let stack = stack_execution.run(processor)?;
  let denied = Trap {
    reason: USER_EXECUTE_PROTECTION,
    value: STACK_TOP.within_limits_subtract(8),
  };

  match Equality::from(stack == denied) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Error::StackExecute(stack.reason, stack.value)),
  }
}

fn check_write_denial(
  kernel: &mut Kernel,
  browser: &mut Task<'_>,
  borrowed: HandleValue,
) -> Result<&'static [u8], Error> {
  let write_denial = match kernel.authorize_mapping(browser.id, borrowed, MappingAccess::Write) {
    Err(HandleError::AccessDenied(Right::Write)) => Ok(()),
    Ok(_granted) => Err(Error::UnexpectedMapping),
    Err(_other_denial) => Err(Error::UnexpectedMapping),
  };
  write_denial?;
  let read_supervisor = Program::Probe(Probe::ReadSupervisor).bytes()?;
  Ok(read_supervisor)
}

struct FrameHandles {
  source: HandleValue,
  borrowed: HandleValue,
}

fn check_revocation(
  kernel: &mut Kernel,
  (renderer, browser): (&mut Task<'_>, &mut Task<'_>),
  browser_process: &CreatedProcess,
  handles: FrameHandles,
  processor: &mut impl UserExecution,
) -> Result<(), Error> {
  let FrameHandles { source, borrowed } = handles;
  kernel.revoke(renderer.id, source)?;
  expect_unmapped(kernel, browser, borrowed, HandleError::BadHandle, processor)?;

  check_frame_owner(
    kernel,
    (renderer, browser),
    browser_process,
    processor,
    source,
  )
}

fn check_frame_owner(
  kernel: &mut Kernel,
  (renderer, browser): (&mut Task<'_>, &mut Task<'_>),
  browser_process: &CreatedProcess,
  processor: &mut impl UserExecution,
  source: HandleValue,
) -> Result<(), Error> {
  let read = Program::Browser.bytes()?;
  let entry = renderer.enter_mapped(kernel, (source, MappingAccess::Read), read, FRAME_ADDRESS);
  let owner = entry.run(processor)?;

  match owner {
    Trap {
      reason: 0,
      value: READ,
    } => {}
    Trap { reason, value } => return Err(Error::FrameOwner(reason, value)),
  }

  verify_close_revocation(
    kernel,
    (renderer, browser),
    browser_process,
    processor,
    (source, read),
  )
}

fn verify_close_revocation(
  kernel: &mut Kernel,
  (renderer, browser): (&mut Task<'_>, &mut Task<'_>),
  browser_process: &CreatedProcess,
  processor: &mut impl UserExecution,
  (source, read): (HandleValue, &[u8]),
) -> Result<(), Error> {
  let closed = lend_frame(kernel, renderer.id, source, browser_process)?;
  expect_frame_read(kernel, browser, closed, (read, FRAME_ADDRESS), processor)?;
  kernel.close(browser.id, closed)?;
  expect_unmapped(kernel, browser, closed, HandleError::BadHandle, processor)?;

  verify_exit_revocation(
    kernel,
    (renderer, browser),
    browser_process,
    processor,
    (source, read),
  )
}

fn verify_exit_revocation(
  kernel: &mut Kernel,
  (renderer, browser): (&mut Task<'_>, &mut Task<'_>),
  browser_process: &CreatedProcess,
  processor: &mut impl UserExecution,
  (source, read): (HandleValue, &[u8]),
) -> Result<(), Error> {
  let exited = lend_frame(kernel, renderer.id, source, browser_process)?;
  expect_frame_read(kernel, browser, exited, (read, FRAME_ALIAS), processor)?;
  kernel.exit(browser.id)?;
  expect_unmapped(
    kernel,
    browser,
    exited,
    HandleError::ProcessNotFound,
    processor,
  )?;
  kernel.close(renderer.id, source)?;

  Ok(())
}
