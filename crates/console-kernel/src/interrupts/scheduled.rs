//! Shared layout for the normalized x86-64 user trap and its continuation.

use core::mem::{offset_of, size_of};

use console_core_never::Never;
use console_core_number_conversion::resize_unsigned_le_bytes;

use super::{SPURIOUS, TIMER, USER_SYSCALL, Vector};

pub const INVALID_OPCODE: Vector = Vector(6);
pub const NON_MASKABLE_INTERRUPT: Vector = Vector(2);
pub const DOUBLE_FAULT: Vector = Vector(8);
pub const MACHINE_CHECK: Vector = Vector(18);

const GLOBAL_PAGES: i32 = 1 << 7;
const USER_SEGMENT_BASE_WRITES: i32 = 1 << 16;
const EXTENDED_REGISTER_STATE: i32 = 1 << 18;
pub const USER_EXECUTION_CONTROL_MASK: i32 =
  !(GLOBAL_PAGES | USER_SEGMENT_BASE_WRITES | EXTENDED_REGISTER_STATE);

const USER_ADDRESS_LIMIT: u64 = 1 << 47;
const FAST_SYSTEM_CALLS: u32 = 1;
const NO_EXECUTE: u32 = 1 << 11;
const INTERRUPTS_ENABLED: u64 = 1 << 9;
const FIXED_FLAG: u64 = 1 << 1;
const REQUIRED_FLAGS: u64 = INTERRUPTS_ENABLED | FIXED_FLAG;
const ALLOWED_FLAGS: u64 = REQUIRED_FLAGS
  | (1 << 0)
  | (1 << 2)
  | (1 << 4)
  | (1 << 6)
  | (1 << 7)
  | (1 << 8)
  | (1 << 10)
  | (1 << 11)
  | (1 << 16)
  | (1 << 18)
  | (1 << 21);

#[repr(C)]
struct TrapStack {
  vector: u64,
  error_code: u64,
  instruction: u64,
  selector: u64,
  flags: u64,
  stack: u64,
  stack_selector: u64,
  continuation: Continuation,
}

#[repr(C)]
struct Continuation {
  stack: u64,
  page_table: u64,
  user_context: u64,
  alignment: u64,
}

pub const RETURN_CONTEXT_BYTES: u64 = 32;
pub const SCHEDULED_KERNEL_SAVE_BYTES: u16 = 528;
pub const INSTRUCTION_OFFSET: u64 =
  layout_offset(offset_of!(TrapStack, instruction).to_le_bytes());
pub const SELECTOR_OFFSET: u64 = layout_offset(offset_of!(TrapStack, selector).to_le_bytes());
pub const FLAGS_OFFSET: u64 = layout_offset(offset_of!(TrapStack, flags).to_le_bytes());
pub const STACK_OFFSET: u64 = layout_offset(offset_of!(TrapStack, stack).to_le_bytes());
pub const KERNEL_STACK_OFFSET: u64 =
  layout_offset(offset_of!(TrapStack, continuation.stack).to_le_bytes());
pub const KERNEL_PAGE_TABLE_OFFSET: u64 =
  layout_offset(offset_of!(TrapStack, continuation.page_table).to_le_bytes());
pub const USER_CONTEXT_OFFSET: u64 =
  layout_offset(offset_of!(TrapStack, continuation.user_context).to_le_bytes());

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "assembly operands require integer constants and the compiler supplies each offset"
  )
)]
const fn layout_offset<const BYTES: usize>(offset: [u8; BYTES]) -> u64 {
  let Ok(bytes) = resize_unsigned_le_bytes(offset);
  u64::from_le_bytes(bytes)
}

const _: () = {
  assert!(size_of::<Continuation>() == 32);
  assert!(size_of::<TrapStack>() == 88);
  assert!(INSTRUCTION_OFFSET == 16);
  assert!(SELECTOR_OFFSET == 24);
  assert!(FLAGS_OFFSET == 32);
  assert!(STACK_OFFSET == 40);
  assert!(KERNEL_STACK_OFFSET == 56);
  assert!(KERNEL_PAGE_TABLE_OFFSET == 64);
  assert!(USER_CONTEXT_OFFSET == 72);
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskTrap {
  SystemCall,
  Timer,
  Spurious,
  InvalidOpcode,
  Exception(Vector),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidReturn {
  InstructionAddress,
  StackAddress,
  Flags,
}

pub struct UserReturn {
  pub instruction: u64,
  pub stack: u64,
  pub flags: u64,
}

pub fn check_return(frame: UserReturn) -> Result<(), InvalidReturn> {
  match (
    (frame.instruction < USER_ADDRESS_LIMIT).then_some(()),
    (frame.stack < USER_ADDRESS_LIMIT).then_some(()),
    (frame.flags & !ALLOWED_FLAGS == 0 && frame.flags & REQUIRED_FLAGS == REQUIRED_FLAGS)
      .then_some(()),
  ) {
    (None, _, _) => Err(InvalidReturn::InstructionAddress),
    (Some(()), None, _) => Err(InvalidReturn::StackAddress),
    (Some(()), Some(()), None) => Err(InvalidReturn::Flags),
    (Some(()), Some(()), Some(())) => Ok(()),
  }
}

pub fn configure_extended_features(previous: u32) -> Result<u32, Never> {
  Ok((previous | NO_EXECUTE) & !FAST_SYSTEM_CALLS)
}

pub fn restrict_execution_controls(previous: u64) -> Result<u64, Never> {
  let mask = u64::from_le_bytes(i64::from(USER_EXECUTION_CONTROL_MASK).to_le_bytes());

  Ok(previous & mask)
}

pub fn classify(vector: Vector) -> Result<TaskTrap, Never> {
  Ok(match vector {
    USER_SYSCALL => TaskTrap::SystemCall,
    TIMER => TaskTrap::Timer,
    SPURIOUS => TaskTrap::Spurious,
    INVALID_OPCODE => TaskTrap::InvalidOpcode,
    fault => TaskTrap::Exception(fault),
  })
}

#[cfg(kani)]
mod proofs {
  use super::*;
  use crate::interrupts::{Address, ByteCount, stack_top};

  #[kani::proof]
  fn arbitrary_trap_vectors_have_only_the_declared_scheduled_meaning() {
    let vector = Vector(kani::any());
    let Ok(trap) = classify(vector);
    assert!((trap == TaskTrap::SystemCall) == (vector == USER_SYSCALL));
    assert!((trap == TaskTrap::Timer) == (vector == TIMER));
    assert!((trap == TaskTrap::Spurious) == (vector == SPURIOUS));
    assert!((trap == TaskTrap::InvalidOpcode) == (vector == INVALID_OPCODE));
    if let TaskTrap::Exception(found) = trap {
      assert!(found == vector);
    }
  }

  #[kani::proof]
  fn the_user_trap_and_kernel_continuation_fit_one_reserved_stack() {
    let first: u64 = kani::any();
    let bytes: u64 = kani::any();
    kani::assume(first % 16 == 0 && bytes % 16 == 0);
    kani::assume(bytes >= 4096);
    let Ok(Address(top)) = stack_top(Address(first), ByteCount(bytes)) else {
      return;
    };
    let trap_base = top - RETURN_CONTEXT_BYTES - 56;
    assert!(trap_base >= first);
    assert!(trap_base + 8 + USER_CONTEXT_OFFSET <= top);
    assert!(trap_base + 56 == top - RETURN_CONTEXT_BYTES);
    assert!(KERNEL_STACK_OFFSET + 8 <= KERNEL_PAGE_TABLE_OFFSET);
    assert!(KERNEL_PAGE_TABLE_OFFSET + 8 <= USER_CONTEXT_OFFSET);
  }

  #[kani::proof]
  fn arbitrary_saved_registers_cannot_supply_a_privileged_or_invalid_return_frame() {
    let instruction: u64 = kani::any();
    let stack: u64 = kani::any();
    let flags: u64 = kani::any();
    let accepted = check_return(UserReturn {
      instruction,
      stack,
      flags,
    })
    .is_ok();
    if accepted {
      assert!(instruction >> 47 == 0 && stack >> 47 == 0);
      assert!(flags & 0x202 == 0x202);
      assert!(flags & 0x001a_f028 == 0);
      assert!(flags >> 22 == 0);
    } else {
      assert!(
        instruction >= USER_ADDRESS_LIMIT
          || stack >= USER_ADDRESS_LIMIT
          || flags & !ALLOWED_FLAGS != 0
          || flags & REQUIRED_FLAGS != REQUIRED_FLAGS
      );
    }
    kani::cover!(accepted);
  }

  #[kani::proof]
  fn arbitrary_extended_features_cannot_leave_the_fast_system_call_entry_enabled() {
    let previous: u32 = kani::any();
    let Ok(configured) = configure_extended_features(previous);
    assert!(configured & 1 == 0);
    assert!(configured & (1 << 11) != 0);
    assert!((configured ^ previous) & !0x801 == 0);
  }

  #[kani::proof]
  fn scheduled_execution_disables_only_the_declared_control_bits() {
    let previous: u64 = kani::any();
    let Ok(restricted) = restrict_execution_controls(previous);
    let disabled = (1 << 7) | (1 << 16) | (1 << 18);

    assert!(restricted & disabled == 0);
    assert!(restricted & !disabled == previous & !disabled);
    let Ok(repeated) = restrict_execution_controls(restricted);
    assert!(repeated == restricted);
  }
}
