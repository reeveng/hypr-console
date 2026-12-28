//! A four-level address space for the built-in user programs. Each root
//! keeps the firmware's identity map at supervisor privilege and adds one
//! branch for user pages. The two roots can point at the same frame with
//! different permissions. The boot frame cursor reserves this storage before
//! the heap takes ownership of the remaining frames.
//! Lending that cursor to `IdentityMappedFrames` requires exclusive ownership
//! of its remaining identity-mapped, writable pages. A reservation keeps its
//! pages exclusively owned and mapped for the kernel's lifetime.

use console_core_arithmetic::WithinLimits;
use console_core_computer_concepts::Equality;
use core::arch::{asm, x86_64::__cpuid};
use core::fmt;
use core::mem::{offset_of, size_of};

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::frame_mappings::{
  FrameAccess, InvalidFrame, NewBranch, UserBranchError, UserPage, clear_frame, supervisor_entry,
  user_branch, user_leaf, with_frame_mapping,
};
use console_kernel::handles::{HandleError, HandleValue, Kernel, MappingAccess, ProcessId};
use console_kernel::interrupts::Address;
use console_kernel::interrupts::scheduled::configure_extended_features;
use console_kernel::memory::{Frames, MemoryError, PAGE};

use super::document::wire::{DOCUMENT_ADDRESS, Document};
use super::{BootstrapProcessor, Trap, UserExecution};

pub(super) const CODE_ADDRESS: u64 = 0x4000_0000_0000;
pub(super) const STACK_TOP: u64 = CODE_ADDRESS + 3 * PAGE;
#[cfg(feature = "native-ipc-benchmark")]
pub(super) const BENCHMARK_STACK_TOP: u64 = CODE_ADDRESS + 9 * PAGE;
#[cfg(feature = "native-ipc-benchmark")]
pub(super) const BENCHMARK_RING: u64 = BENCHMARK_STACK_TOP - PAGE;
#[cfg(feature = "native-ipc-benchmark")]
pub(super) const BENCHMARK_RING_BYTES: u64 = PAGE;
pub const FRAME_ADDRESS: u64 = CODE_ADDRESS + 4 * PAGE;
pub const FRAME_ALIAS: u64 = FRAME_ADDRESS + PAGE;
const TRAP_STACK_BYTES: u64 = 16_384;

const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
const FIVE_LEVELS: u64 = 1 << 12;
const PCID: u64 = 1 << 17;
const EFER: u32 = 0xc000_0080;
const SYSENTER_CODE_SELECTOR: u32 = 0x174;
const SYSENTER_SUPPORTED: u32 = 1 << 11;

#[repr(C, align(4096))]
struct Page<T>(T);

type Table = Page<[u64; 512]>;

#[repr(C)]
struct Leaves {
  code: u64,
  guard: u64,
  stack: u64,
  gap: u64,
  frame: [u64; 2],
  document: u64,
  benchmark_guard: u64,
  benchmark_stack: u64,
  unused: [u64; 503],
}

const _: [(); 4096] = [(); size_of::<Leaves>()];
const _: [(); 32] = [(); offset_of!(Leaves, frame)];
const _: () = assert!(DOCUMENT_ADDRESS == CODE_ADDRESS + 6 * PAGE);
const _: () = assert!(offset_of!(Leaves, document) == 48);
#[cfg(feature = "native-ipc-benchmark")]
const _: () = assert!(BENCHMARK_STACK_TOP == CODE_ADDRESS + 9 * PAGE);
#[cfg(feature = "native-ipc-benchmark")]
const _: () = assert!(offset_of!(Leaves, benchmark_stack) == 64);

pub struct Frame(Page<[u32; 1024]>);

#[repr(C)]
pub struct AddressSpace {
  root: Table,
  directory_pointer: Table,
  directory: Table,
  leaves: Page<Leaves>,
  code: Page<[u8; 4096]>,
  stack: Page<[u8; 4096]>,
}

#[repr(C)]
pub struct Reserved {
  pub renderer: AddressSpace,
  pub browser: AddressSpace,
  pub frame: Frame,
  document: Page<Document>,
  #[cfg(feature = "native-task-scheduling")]
  pub(super) scheduled: [AddressSpace; 3],
  #[cfg(feature = "consoleos")]
  pub(super) desktop: [AddressSpace; 3],
  #[cfg(feature = "native-session")]
  pub(super) reader: AddressSpace,
  #[cfg(feature = "native-ipc-benchmark")]
  benchmark_ring: Page<[u64; 512]>,
  trap_stack: Page<[u8; 16_384]>,
}

pub(super) struct Task<'space> {
  pub(super) id: ProcessId,
  pub(super) space: &'space mut AddressSpace,
  pub(super) stack: u64,
  frame_address: u64,
}

#[derive(Clone, Copy)]
pub(super) struct UserCall {
  pub(super) stack: u64,
  pub(super) argument: u64,
}

pub(crate) struct PreparedEntry {
  page_table: u64,
  call: UserCall,
}

impl<'space> Task<'space> {
  pub(super) fn new(
    id: ProcessId,
    space: &'space mut AddressSpace,
    stack: Address,
    frame: &Frame,
  ) -> Result<Self, Never> {
    let Ok(frame_address) = frame.identity_address();

    Ok(Self {
      id,
      space,
      stack: stack.0,
      frame_address,
    })
  }

  pub(super) fn enter_mapped<Processor: UserExecution>(
    &mut self,
    kernel: &mut Kernel,
    (frame, access): (HandleValue, MappingAccess),
    program: &[u8],
    argument: u64,
  ) -> impl Effect<Trap, super::Error, Processor> {
    move |processor: &mut Processor| {
      let authority = kernel.authorize_mapping(self.id, frame, access)?;

      match Equality::from(authority.address() == self.frame_address) {
        Equality::Equal => {}
        Equality::Unequal => {
          return Err(super::Error::from(PagingError::InvalidFrame));
        }
      }

      let AddressSpace {
        root,
        leaves,
        code,
        stack,
        ..
      } = &mut *self.space;
      let call = UserCall {
        stack: self.stack,
        argument,
      };
      let outcome = with_frame_mapping(authority, &mut leaves.0.frame, move || {
        run_program((root, code, stack), program, call, None, processor)
      })
      .map_err(PagingError::from)?;
      let trap = outcome?;

      Ok(trap)
    }
  }
}

#[cfg(not(feature = "native-task-scheduling"))]
const BASE_PAGES: u64 = 18;
#[cfg(all(
  feature = "native-task-scheduling",
  not(feature = "native-ipc-benchmark")
))]
const BASE_PAGES: u64 = 36;
#[cfg(feature = "native-ipc-benchmark")]
const BASE_PAGES: u64 = 37;

#[cfg(feature = "native-session")]
const SESSION_PAGES: u64 = {
  let Ok(total) = WithinLimits(BASE_PAGES).add(6);
  total
};
#[cfg(not(feature = "native-session"))]
const SESSION_PAGES: u64 = BASE_PAGES;
#[cfg(feature = "consoleos")]
const RESERVED_PAGES: u64 = {
  let Ok(total) = WithinLimits(SESSION_PAGES).add(18);
  total
};
#[cfg(not(feature = "consoleos"))]
const RESERVED_PAGES: u64 = SESSION_PAGES;
const _: () = assert!(
  u64::from_le_bytes(size_of::<Reserved>().to_le_bytes()) == {
    let Ok(value) = WithinLimits(RESERVED_PAGES).multiply(PAGE);
    value
  }
);

pub(crate) struct IdentityMappedFrames<'cursor, 'map> {
  frames: &'cursor mut Frames<'map>,
}

impl<'cursor, 'map> IdentityMappedFrames<'cursor, 'map> {
  pub(crate) unsafe fn borrow(frames: &'cursor mut Frames<'map>) -> Result<Self, Never> {
    Ok(Self { frames })
  }
}

#[derive(Debug)]
pub enum PagingError {
  Unsupported,
  UserSlotOccupied,
  ProgramTooLarge,
  InvalidFrame,
}

impl fmt::Display for PagingError {
  fn fmt(&self, into: &mut fmt::Formatter<'_>) -> fmt::Result {
    into.write_str(match self {
      Self::Unsupported => "user tasks require four-level paging, NX and PCID disabled",
      Self::UserSlotOccupied => "the user virtual address range overlaps the firmware map",
      Self::ProgramTooLarge => "the user program does not fit into a code page",
      Self::InvalidFrame => "the frame has an invalid physical address",
    })
  }
}

impl From<UserBranchError> for PagingError {
  fn from(error: UserBranchError) -> Self {
    match error {
      UserBranchError::Occupied => Self::UserSlotOccupied,
      UserBranchError::InvalidFrame => Self::InvalidFrame,
    }
  }
}

impl From<InvalidFrame> for PagingError {
  fn from(_invalid: InvalidFrame) -> Self {
    Self::InvalidFrame
  }
}

impl<T> Page<T> {
  fn physical(&self) -> Result<u64, Never> {
    Ok(u64::from_le_bytes(
      core::ptr::from_ref(self).expose_provenance().to_le_bytes(),
    ))
  }
}

impl Frame {
  pub fn identity_address(&self) -> Result<u64, Never> {
    self.0.physical()
  }

  pub fn pixels(&self) -> Result<&[u32; 1024], Never> {
    Ok(&self.0.0)
  }

  pub(super) fn scrub(&mut self) -> Result<(), Never> {
    clear_frame(&mut self.0.0)
  }

  pub(super) fn register(
    &self,
    kernel: &mut Kernel,
    owner: ProcessId,
  ) -> Result<HandleValue, HandleError> {
    let Ok(address) = self.identity_address();

    kernel.record_frame(owner, address)
  }
}

impl Reserved {
  #[cfg(feature = "native-task-scheduling")]
  fn prepare_tasks(&mut self) -> Result<(), PagingError> {
    let supervisor = &self.renderer.root;

    for space in &mut self.scheduled {
      space.inherit(supervisor)?;
    }

    #[cfg(feature = "consoleos")]
    for space in &mut self.desktop {
      space.inherit(supervisor)?;
    }

    #[cfg(feature = "native-session")]
    self.reader.inherit(supervisor)?;

    Ok(())
  }

  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) fn prepare_benchmark_ring(&mut self) -> Result<u64, Never> {
    self.benchmark_ring.0.fill(0);
    self.benchmark_ring.physical()
  }

  pub(super) fn form(&mut self) -> Result<&mut [u8; 16], Never> {
    Ok(&mut self.document.0.field)
  }

  pub(super) fn load_document(&mut self, document: Document) -> Result<(), PagingError> {
    let Ok(address) = self.document.physical();
    self.document.0 = document;
    let checked_value = user_leaf(address, UserPage::Data(FrameAccess::Read))?;
    self.renderer.leaves.0.document = checked_value;

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the reserved physical address becomes a Rust pointer only when its ownership is borrowed"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the exclusive identity-mapped frames are initialized before creating a typed Reserved borrow"
    )
  )]
  #[must_use = "provide identity-mapped memory for the reservation"]
  pub(crate) fn take<'cursor, 'map>()
  -> impl Effect<&'static mut Self, MemoryError, IdentityMappedFrames<'cursor, 'map>> {
    |memory: &mut IdentityMappedFrames<'cursor, 'map>| {
      let address = memory.frames.take(RESERVED_PAGES)?;
      let at = usize::try_from(address).map_err(|_too_wide| MemoryError::Overflow)?;
      let reserved = core::ptr::with_exposed_provenance_mut::<Self>(at);

      // SAFETY: IdentityMappedFrames owns writable, identity-mapped RAM. The cursor has removed these page-aligned frames from the range available to the heap. Zero is valid for every member of Reserved.
      unsafe {
        reserved.cast::<u8>().write_bytes(0, size_of::<Self>());
        Ok(&mut *reserved)
      }
    }
  }

  pub fn trap_stack(&self) -> Result<Address, MemoryError> {
    let offset = TRAP_STACK_BYTES
      .checked_sub(super::RETURN_CONTEXT_BYTES)
      .ok_or(MemoryError::Overflow)?;
    let Ok(base) = self.trap_stack.physical();
    let stack = base.checked_add(offset).ok_or(MemoryError::Overflow)?;

    Ok(Address(stack))
  }

  pub(crate) fn prepare<Processor: UserExecution>(
    &mut self,
  ) -> impl Effect<(), PagingError, Processor> {
    move |processor: &mut Processor| processor.prepare(self)
  }
}

impl UserExecution for BootstrapProcessor {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this reads the active CR3 and copies entries from its firmware-owned identity-mapped page"
    )
  )]
  fn prepare(&mut self, memory: &mut Reserved) -> Result<(), PagingError> {
    enable_nx()?;

    let kernel: u64;

    // SAFETY: the boot code is running in kernel mode on the BSP.
    unsafe { asm!("mov {}, cr3", out(reg) kernel, options(nomem, nostack, preserves_flags)) };

    let root = console_core_number_conversion::checked_index(kernel & ADDRESS)
      .map_err(|_| PagingError::InvalidFrame)?;
    let source = core::ptr::with_exposed_provenance::<u64>(root);

    for (index, (renderer, browser)) in memory
      .renderer
      .root
      .0
      .iter_mut()
      .zip(&mut memory.browser.root.0)
      .enumerate()
    {
      // SAFETY: CR3 names the identity-mapped firmware root, a page of 512 entries. The CPU may update accessed bits while it is active.
      let inherited = unsafe { source.add(index).read_volatile() };
      let Ok(supervisor) = supervisor_entry(inherited);

      *renderer = supervisor;
      *browser = supervisor;
    }

    #[cfg(feature = "native-task-scheduling")]
    memory.prepare_tasks()?;

    memory.renderer.map_user_pages()?;
    memory.browser.map_user_pages()
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the assembly enters the selected bounded user program after installing its prepared address space"
    )
  )]
  fn enter(
    &mut self,
    PreparedEntry { page_table, call }: PreparedEntry,
    observed: Option<&mut [u64; 3]>,
  ) -> Result<Trap, Never> {
    // SAFETY: the physical pages and trap stack belong to the fixed boot reservation.
    // No Rust access to the frame overlaps these fixed user programs. The assembly
    // restores the kernel page root before returning.
    let trap = unsafe {
      match observed {
        Some(registers) => super::console_probe_user(
          page_table,
          CODE_ADDRESS,
          STACK_TOP,
          call.stack,
          call.argument,
          registers,
        ),
        None => super::console_enter_user(
          page_table,
          CODE_ADDRESS,
          STACK_TOP,
          call.stack,
          call.argument,
        ),
      }
    };

    Ok(trap)
  }
}

impl AddressSpace {
  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) fn share_benchmark_stack(&mut self, task: &Self) -> Result<(), PagingError> {
    let Ok(frame) = task.stack.physical();
    self.map_benchmark_page(frame)
  }

  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) fn map_benchmark_page(&mut self, frame: u64) -> Result<(), PagingError> {
    let leaf = user_leaf(frame, UserPage::Data(FrameAccess::Write))?;
    self.leaves.0.benchmark_stack = leaf;

    Ok(())
  }

  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) fn clear_benchmark_stack(&mut self) -> Result<(), Never> {
    self.leaves.0.benchmark_stack = 0;
    Ok(())
  }

  #[cfg(feature = "native-task-scheduling")]
  pub(super) fn load(&mut self, program: &[u8]) -> Result<u64, PagingError> {
    load_code(&mut self.code, &mut self.stack, program)?;
    let Ok(root) = self.root.physical();
    Ok(root)
  }

  #[cfg(feature = "native-hibernation")]
  pub(super) fn task_stack(&mut self) -> Result<&mut console_kernel::hibernation::Stack, Never> {
    Ok(&mut self.stack.0)
  }

  #[cfg(feature = "native-task-scheduling")]
  fn inherit(&mut self, supervisor: &Table) -> Result<(), PagingError> {
    self.root.0 = supervisor.0;
    self.map_user_pages()
  }

  fn map_user_pages(&mut self) -> Result<(), PagingError> {
    let Ok(pointer_at) = self.directory_pointer.physical();
    let Ok(directory_at) = self.directory.physical();
    let Ok(leaves_at) = self.leaves.physical();
    let (planned_code, planned_stack) = self.plan_user_pages()?;
    let root = self
      .root
      .0
      .get_mut(128)
      .ok_or(PagingError::UserSlotOccupied)?;

    let [pointer, ..] = &mut self.directory_pointer.0;
    let [directory_entry, ..] = &mut self.directory.0;
    let planned_root = user_branch(NewBranch {
      previous: *root,
      table: pointer_at,
    })?;
    let planned_pointer = user_branch(NewBranch {
      previous: *pointer,
      table: directory_at,
    })?;
    let planned_directory = user_branch(NewBranch {
      previous: *directory_entry,
      table: leaves_at,
    })?;

    *root = planned_root;
    *pointer = planned_pointer;
    *directory_entry = planned_directory;
    self.leaves.0.code = planned_code;
    self.leaves.0.stack = planned_stack;

    Ok(())
  }

  fn plan_user_pages(&mut self) -> Result<(u64, u64), PagingError> {
    let Ok(code) = self.code.physical();
    let Ok(stack) = self.stack.physical();
    let planned_code = user_leaf(code, UserPage::Code)?;
    let planned_stack = user_leaf(stack, UserPage::Data(FrameAccess::Write))?;
    Ok((planned_code, planned_stack))
  }

  pub(super) fn enter<Processor: UserExecution>(
    &mut self,
    program: &[u8],
    call: UserCall,
  ) -> impl Effect<Trap, PagingError, Processor> {
    move |processor: &mut Processor| {
      run_program(
        (&mut self.root, &mut self.code, &mut self.stack),
        program,
        call,
        None,
        processor,
      )
    }
  }

  pub(super) fn probe<Processor: UserExecution>(
    &mut self,
    program: &[u8],
    call: UserCall,
    observed: &mut [u64; 3],
  ) -> impl Effect<Trap, PagingError, Processor> {
    move |processor: &mut Processor| {
      run_program(
        (&mut self.root, &mut self.code, &mut self.stack),
        program,
        call,
        Some(observed),
        processor,
      )
    }
  }
}

fn run_program(
  (root, code, stack): (&mut Table, &mut Page<[u8; 4096]>, &mut Page<[u8; 4096]>),
  program: &[u8],
  call: UserCall,
  observed: Option<&mut [u64; 3]>,
  processor: &mut impl UserExecution,
) -> Result<Trap, PagingError> {
  load_code(code, stack, program)?;
  let Ok(page_table) = root.physical();
  let Ok(trap) = processor.enter(PreparedEntry { page_table, call }, observed);

  Ok(trap)
}

fn load_code(
  code: &mut Page<[u8; 4096]>,
  stack: &mut Page<[u8; 4096]>,
  program: &[u8],
) -> Result<(), PagingError> {
  let (head, tail) = code
    .0
    .split_at_mut_checked(program.len())
    .ok_or(PagingError::ProgramTooLarge)?;

  for (destination, source) in head.iter_mut().zip(program) {
    *destination = *source;
  }

  tail.fill(0xcc);
  stack.0.fill(0);

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the paging adapter reads CR4 and sets EFER.NXE after checking CPU support"
  )
)]
fn enable_nx() -> Result<(), PagingError> {
  let controls: u64;

  // SAFETY: the BSP is already in long mode with a readable CR4.
  unsafe { asm!("mov {}, cr4", out(reg) controls, options(nomem, nostack, preserves_flags)) };

  validate_controls(controls)?;
  configure_nx()
}

fn validate_controls(controls: u64) -> Result<(), PagingError> {
  match __cpuid(0x8000_0000).eax {
    0x8000_0001.. => {}
    _without_extended_features => return Err(PagingError::Unsupported),
  }

  let execute_disable = __cpuid(0x8000_0001).edx & 1_u32.wrapping_shl(20);

  match (execute_disable, controls & (FIVE_LEVELS | PCID)) {
    (1.., 0) => {}
    (0, _) | (_, 1..) => return Err(PagingError::Unsupported),
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the paging adapter reads CR4 and sets EFER.NXE after checking CPU support"
  )
)]
fn configure_nx() -> Result<(), PagingError> {
  let low: u32;
  let high: u32;

  // SAFETY: long mode exposes this register and processor identification confirmed
  // execute-disable support. The interrupt gate is the installed system call entry.
  unsafe {
    asm!("rdmsr", in("ecx") EFER, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
  }

  let Ok(configured) = configure_extended_features(low);

  // SAFETY: the previous bits are preserved except for enabling execute-disable
  // and disabling the unused fast system call entry.
  unsafe {
    asm!("wrmsr", in("ecx") EFER, in("eax") configured, in("edx") high, options(nostack, preserves_flags));
  }

  match __cpuid(1).edx & SYSENTER_SUPPORTED {
    0 => {}
    1.. => {
      // SAFETY: processor identification says this register exists. A zero code
      // selector disables the entry and is a valid register value.
      unsafe {
        asm!("wrmsr", in("ecx") SYSENTER_CODE_SELECTOR, in("eax") 0_u32, in("edx") 0_u32, options(nostack, preserves_flags));
      }
    }
  }

  Ok(())
}

#[cfg(feature = "consoleos")]
impl AddressSpace {
  #[doc = "Borrow the trapped task’s display buffer and incoming edit on its private stack."]
  pub(super) fn fields(&mut self) -> Result<&mut [[u8; 64]; 2], PagingError> {
    self
      .stack
      .0
      .as_chunks_mut::<64>()
      .0
      .first_chunk_mut()
      .ok_or(PagingError::ProgramTooLarge)
  }
}
