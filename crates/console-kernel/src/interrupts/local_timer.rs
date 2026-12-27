//! Writable register addresses used by the local interrupt controller timer.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;

use super::{Address, LocalController};

#[derive(Clone, Copy)]
pub enum Register {
  TaskPriority,
  EndOfInterrupt,
  SpuriousVector,
  TimerEntry,
  InitialCount,
  Divide,
}

impl Register {
  fn offset(self) -> Result<u32, Never> {
    match self {
      Self::TaskPriority => Ok(0x80),
      Self::EndOfInterrupt => Ok(0xb0),
      Self::SpuriousVector => Ok(0xf0),
      Self::TimerEntry | Self::InitialCount | Self::Divide => self.timer_offset(),
    }
  }

  fn timer_offset(self) -> Result<u32, Never> {
    Ok(match self {
      Self::TimerEntry => 0x320,
      Self::InitialCount => 0x380,
      Self::Divide => 0x3e0,
      Self::TaskPriority | Self::EndOfInterrupt | Self::SpuriousVector => 0,
    })
  }
}

const REGISTER_BASE: u32 = 0x800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteTarget {
  Memory(Address),
  Register(u32),
  Disabled,
}

pub fn write_target(
  controller: LocalController,
  register: Register,
) -> Result<WriteTarget, Never> {
  let Ok(offset) = register.offset();
  Ok(match controller {
    LocalController::MemoryMapped(base) => {
      WriteTarget::Memory(Address(base.0.within_limits_add(u64::from(offset))))
    }
    LocalController::RegisterMapped => {
      WriteTarget::Register(REGISTER_BASE.within_limits_add(offset.unbounded_shr(4)))
    }
    LocalController::Disabled => WriteTarget::Disabled,
  })
}

#[cfg(kani)]
mod proofs {
  use super::*;

  #[kani::proof]
  fn arbitrary_controller_bits_choose_only_a_writable_timer_target() {
    let value: u64 = kani::any();
    let register = match kani::any::<u8>() % 6 {
      0 => Register::TaskPriority,
      1 => Register::EndOfInterrupt,
      2 => Register::SpuriousVector,
      3 => Register::TimerEntry,
      4 => Register::InitialCount,
      _ => Register::Divide,
    };
    let Ok(controller) = LocalController::read(value);
    let Ok(target) = write_target(controller, register);
    let expected: u32 = match register {
      Register::TaskPriority => 0x80,
      Register::EndOfInterrupt => 0xb0,
      Register::SpuriousVector => 0xf0,
      Register::TimerEntry => 0x320,
      Register::InitialCount => 0x380,
      Register::Divide => 0x3e0,
    };

    match (controller, target) {
      (LocalController::MemoryMapped(base), WriteTarget::Memory(address)) => {
        assert!(base.0 & 0xfff == 0);
        assert!(address.0 - base.0 == u64::from(expected));
        assert!(address.0 & 15 == 0);
        assert!(address.0 + 4 <= base.0 + 4096);
      }
      (LocalController::RegisterMapped, WriteTarget::Register(number)) => {
        assert!(number == 0x800 + (expected >> 4));
        assert!(matches!(
          number,
          0x808 | 0x80b | 0x80f | 0x832 | 0x838 | 0x83e
        ));
      }
      (LocalController::Disabled, WriteTarget::Disabled) => {}
      _ => assert!(false),
    }
  }
}
