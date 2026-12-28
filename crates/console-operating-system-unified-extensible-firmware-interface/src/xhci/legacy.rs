//! xHCI USB Legacy Support handoff, adapted from nos. See `docs/third-party/nos.txt`.
//! Only the firmware can clear the BIOS-owned semaphore. On timeout this
//! driver leaves the controller to firmware.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_state_machine::portable::Effect;

use super::Error;
use super::ring::{ControllerMemory, cycle_count, read32, write32};

const LEGACY: u32 = 1;
const BIOS_OWNED: u32 = 1 << 16;
const OS_OWNED: u32 = 1 << 24;
const CONTROL_KEEP: u32 = 0x000e_1fee;
const ACK_SMI: u32 = 0xe000_0000;
const WAIT_CYCLES: u64 = 6_000_000_000;

pub(super) struct Capabilities {
  pub(super) base: u64,
  pub(super) parameters: u32,
}

impl Capabilities {
  #[must_use = "provide controller memory to claim ownership from firmware"]
  pub(super) fn claim<Dependency: ControllerMemory>(self) -> impl Effect<(), Error, Dependency> {
    move |memory: &mut Dependency| self.claim_with(memory)
  }

  fn claim_with(self, memory: &mut impl ControllerMemory) -> Result<(), Error> {
    let offset = u64::from(self.parameters.wrapping_shr(16)).within_limits_multiply(4);

    match offset {
      0 => Ok(()),
      _ => self.walk(offset, memory),
    }
  }

  fn walk(self, mut offset: u64, memory: &mut impl ControllerMemory) -> Result<(), Error> {
    for _entry in 0..64_u8 {
      (0x20..=0x3ff8)
        .contains(&offset)
        .then_some(())
        .ok_or(Error::Registers)?;

      let step = inspect(self.base.within_limits_add(offset), memory)?;

      match step {
        0 => return Ok(()),
        words => offset = offset.within_limits_add(words.within_limits_multiply(4)),
      }
    }

    Err(Error::Registers)
  }
}

fn claim_legacy(
  address: u64,
  flags: u32,
  memory: &mut impl ControllerMemory,
) -> Result<(), Error> {
  let Ok(()) = write32(address, flags | OS_OWNED).run(memory);
  let Ok(start) = cycle_count().run(memory);

  for _poll in 0..WAIT_CYCLES {
    let Ok(current) = read32(address).run(memory);
    let Ok(now) = cycle_count().run(memory);

    match (
      current & (BIOS_OWNED | OS_OWNED),
      now.wrapping_sub(start) >= WAIT_CYCLES,
    ) {
      (OS_OWNED, _) => {
        let control = address.within_limits_add(4);
        let Ok(settings) = read32(control).run(memory);
        let Ok(()) = write32(control, (settings & CONTROL_KEEP) | ACK_SMI).run(memory);

        return Ok(());
      }
      (_, true) => break,
      (_, false) => core::hint::spin_loop(),
    }
  }

  Err(Error::Timeout("USB firmware ownership handoff"))
}

fn inspect(capability: u64, memory: &mut impl ControllerMemory) -> Result<u64, Error> {
  let Ok(flags) = read32(capability).run(memory);

  match flags & 0xff {
    LEGACY => {
      claim_legacy(capability, flags, memory)?;
      Ok(0)
    }
    _ => Ok(u64::from(flags.wrapping_shr(8) & 0xff)),
  }
}
