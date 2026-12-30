//! Single-segment DMA rings adapted from the nos polling driver.
//! See `docs/third-party/nos.txt` for the copyright and license. The cycle bit publishes a
//! transfer after all of its payload and later entries are available.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_computer_concepts::Equality;
use core::ptr;
use core::sync::atomic::{Ordering, compiler_fence};

use console_core_never::Never;
use console_core_state_machine::portable::Effect;

use super::regs::*;

pub(super) const RING_LENGTH: u32 = 64;
const LAST_LINK: u32 = {
  let Ok(value) = WithinLimits(RING_LENGTH).subtract(1);
  value
};
const TRB_BYTES: u64 = 16;

pub(super) trait ControllerMemory {
  fn read_word(&mut self, address: u64) -> Result<u32, Never>;

  fn write_word(&mut self, address: u64, value: u32) -> Result<(), Never>;

  fn copy_buffer(&mut self, address: u64, destination: &mut [u8]) -> Result<(), Never>;

  fn cycles(&self) -> Result<u64, Never>;
}

pub(super) struct LocalControllerMemory;

impl LocalControllerMemory {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl ControllerMemory for LocalControllerMemory {
  fn read_word(&mut self, address: u64) -> Result<u32, Never> {
    read_word_locally(address)
  }

  fn write_word(&mut self, address: u64, value: u32) -> Result<(), Never> {
    write_word_locally(address, value)
  }

  fn copy_buffer(&mut self, address: u64, destination: &mut [u8]) -> Result<(), Never> {
    super::copy_buffer_locally(address, destination)
  }

  fn cycles(&self) -> Result<u64, Never> {
    super::timestamp_locally()
  }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Trb {
  pub(super) parameter: u64,
  pub(super) status: u32,
  pub(super) control: u32,
}

const _: [(); 16] = [(); size_of::<Trb>()];

pub(super) struct Ring {
  mapping: Mapping,
  index: u32,
  cycle: u32,
}

impl Ring {
  pub(super) fn new(mapping: Mapping) -> Result<Self, Never> {
    Ok(Self {
      mapping,
      index: 0,
      cycle: 1,
    })
  }

  pub(super) fn dequeue(&self) -> Result<u64, Never> {
    let Ok(position) = self.position();

    Ok(position.bus)
  }

  fn position(&self) -> Result<Mapping, Never> {
    self
      .mapping
      .at(u64::from(self.index).within_limits_multiply(TRB_BYTES))
  }

  #[must_use = "run with the controller memory that owns this ring"]
  pub(super) fn append<const COUNT: usize, Dependency: ControllerMemory>(
    &mut self,
    transfer: [Trb; COUNT],
  ) -> impl Effect<[u64; COUNT], Never, Dependency> {
    move |memory: &mut Dependency| self.append_with(transfer, memory)
  }

  #[cfg_attr(
    dylint_lib = "explicit069_lock_discipline",
    expect(
      explicit069_lock_discipline,
      reason = "the cycle bit hands this transfer to the controller after its DMA words are visible"
    )
  )]
  fn append_with<const COUNT: usize>(
    &mut self,
    transfer: [Trb; COUNT],
    memory: &mut impl ControllerMemory,
  ) -> Result<[u64; COUNT], Never> {
    enum TransferHead {
      Empty,
      Queued { address: u64, control: u32 },
    }

    let mut addresses = [0; COUNT];
    let mut first = TransferHead::Empty;

    for (trb, address) in transfer.into_iter().zip(&mut addresses) {
      let Ok(slot) = self.position();
      let register = slot.cpu;
      let control = trb.control | self.cycle;
      let Ok(()) = Quadword(register).write(trb.parameter).run(memory);
      let Ok(()) = write32(register.within_limits_add(8), trb.status).run(memory);

      match first {
        TransferHead::Empty => {
          first = TransferHead::Queued {
            address: register,
            control,
          }
        }
        TransferHead::Queued { .. } => {
          let Ok(()) = write32(register.within_limits_add(12), control).run(memory);
        }
      }

      *address = slot.bus;
      let Ok(()) = self.advance(memory);
    }

    match first {
      TransferHead::Queued { address, control } => {
        compiler_fence(Ordering::Release);
        let Ok(()) = write32(address.within_limits_add(12), control).run(memory);
      }
      TransferHead::Empty => {}
    }

    Ok(addresses)
  }

  fn advance(&mut self, memory: &mut impl ControllerMemory) -> Result<(), Never> {
    self.index = self.index.within_limits_add(1);

    match Equality::from(self.index == LAST_LINK) {
      Equality::Equal => self.link(memory),
      Equality::Unequal => Ok(()),
    }
  }

  fn link(&mut self, memory: &mut impl ControllerMemory) -> Result<(), Never> {
    let Ok(slot) = self.position();
    let register = slot.cpu;
    let Ok(()) = Quadword(register).write(self.mapping.bus).run(memory);
    let Ok(()) = write32(register.within_limits_add(8), 0).run(memory);
    let Ok(link_type) = trb_type_field(TRB_LINK);
    let control = link_type | TRB_TOGGLE_CYCLE | self.cycle;
    let Ok(()) = write32(register.within_limits_add(12), control).run(memory);
    self.index = 0;
    self.cycle ^= TRB_CYCLE;

    Ok(())
  }

  #[must_use = "run with the controller memory that owns this ring"]
  pub(super) fn pop<Dependency: ControllerMemory>(
    &mut self,
  ) -> impl Effect<Option<Trb>, Never, Dependency> {
    move |memory: &mut Dependency| self.pop_with(memory)
  }

  #[cfg_attr(
    dylint_lib = "explicit069_lock_discipline",
    expect(
      explicit069_lock_discipline,
      reason = "the controller changes the cycle bit after writing the DMA words, which the CPU reads after the fence"
    )
  )]
  fn pop_with(&mut self, memory: &mut impl ControllerMemory) -> Result<Option<Trb>, Never> {
    let Ok(slot) = self.position();
    let register = slot.cpu;
    let Ok(control) = read32(register.within_limits_add(12)).run(memory);

    match Equality::from(control & TRB_CYCLE == self.cycle) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(None),
    }

    compiler_fence(Ordering::Acquire);
    let Ok(parameter) = read64(register, memory);
    let Ok(status) = read32(register.within_limits_add(8)).run(memory);
    let event = Trb {
      parameter,
      status,
      control,
    };
    self.index = self.index.within_limits_add(1);

    match Equality::from(self.index == RING_LENGTH) {
      Equality::Equal => {
        self.index = 0;
        self.cycle ^= TRB_CYCLE;
      }
      Equality::Unequal => {}
    }

    Ok(Some(event))
  }
}

#[derive(Clone, Copy)]
pub(super) struct Mapping {
  pub(super) cpu: u64,
  pub(super) bus: u64,
}

impl Mapping {
  pub(super) fn at(self, offset: u64) -> Result<Self, Never> {
    Ok(Self {
      cpu: self.cpu.within_limits_add(offset),
      bus: self.bus.within_limits_add(offset),
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the fixed-width xHCI address becomes a Rust pointer for the volatile store"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this is the xHCI DWORD store for checked register and DMA offsets"
  )
)]
fn write_word_locally(address: u64, value: u32) -> Result<(), Never> {
  let at = usize::from_le_bytes(address.to_le_bytes());

  // SAFETY: callers supply an aligned DWORD in the controller BAR or an owned
  // DMA page. Volatile access preserves each device-visible store.
  // SAFETY REVIEW: owner=xHCI ring driver | bounds=aligned DWORD within BAR or reserved DMA page | lifetime=while controller remains mapped | synchronization=volatile store ordered by ring publication
  unsafe { ptr::with_exposed_provenance_mut::<u32>(at).write_volatile(value) };

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the fixed-width xHCI address becomes a Rust pointer for the volatile load"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this is the xHCI DWORD load for checked register and DMA offsets"
  )
)]
fn read_word_locally(address: u64) -> Result<u32, Never> {
  let at = usize::from_le_bytes(address.to_le_bytes());
  // SAFETY: callers supply an aligned DWORD in the controller BAR or a DMA page.
  // SAFETY REVIEW: owner=xHCI ring driver | bounds=aligned DWORD within BAR or reserved DMA page | lifetime=while controller remains mapped | synchronization=volatile load under controller ownership protocol
  Ok(unsafe { ptr::with_exposed_provenance::<u32>(at).read_volatile() })
}

#[must_use = "run with the controller memory that owns this ring"]
pub(super) fn write32<Dependency: ControllerMemory>(
  address: u64,
  value: u32,
) -> impl Effect<(), Never, Dependency> {
  move |memory: &mut Dependency| memory.write_word(address, value)
}

#[must_use = "run with the controller memory that owns this ring"]
pub(super) fn read32<Dependency: ControllerMemory>(
  address: u64,
) -> impl Effect<u32, Never, Dependency> {
  move |memory: &mut Dependency| memory.read_word(address)
}

#[must_use = "run with the controller memory that owns this ring"]
pub(super) fn copy_buffer<Dependency: ControllerMemory>(
  address: u64,
  destination: &mut [u8],
) -> impl Effect<(), Never, Dependency> {
  move |memory: &mut Dependency| memory.copy_buffer(address, destination)
}

#[must_use = "run with the controller memory that owns this ring"]
pub(super) fn cycle_count<Dependency: ControllerMemory>() -> impl Effect<u64, Never, Dependency> {
  |memory: &mut Dependency| memory.cycles()
}

pub(super) struct Quadword(pub(super) u64);

impl Quadword {
  #[must_use = "run with the controller memory that owns this ring"]
  pub(super) fn write<Dependency: ControllerMemory>(
    self,
    value: u64,
  ) -> impl Effect<(), Never, Dependency> {
    move |memory: &mut Dependency| {
      let [
        lowest,
        second,
        third,
        fourth,
        fifth,
        sixth,
        seventh,
        highest,
      ] = value.to_le_bytes();
      let lower = u32::from_le_bytes([lowest, second, third, fourth]);
      let upper = u32::from_le_bytes([fifth, sixth, seventh, highest]);
      let Ok(()) = memory.write_word(self.0, lower);

      memory.write_word(self.0.within_limits_add(4), upper)
    }
  }
}

fn read64(address: u64, memory: &mut impl ControllerMemory) -> Result<u64, Never> {
  let Ok(lower) = memory.read_word(address);
  let Ok(upper) = memory.read_word(address.within_limits_add(4));
  let [lowest, second, third, fourth] = lower.to_le_bytes();
  let [fifth, sixth, seventh, highest] = upper.to_le_bytes();

  Ok(u64::from_le_bytes([
    lowest, second, third, fourth, fifth, sixth, seventh, highest,
  ]))
}
