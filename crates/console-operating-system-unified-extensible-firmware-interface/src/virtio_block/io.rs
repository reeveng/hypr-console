//! Virtual block device port and volatile DMA accesses. The boot allocator
//! keeps DMA pages reserved until the guest exits.

use console_core_computer_concepts::Equality;
use core::arch::asm;
use core::ptr;

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::paravirtual_devices::block::split_queue::{
  DMA_BYTES, Descriptor, ReadHeader, SectorData,
};

pub(super) struct Ports(pub(super) u16);

pub(super) trait DeviceAccess {
  fn read_register(&mut self, ports: &Ports, register: Register) -> Result<u32, Never>;

  fn write_register(
    &mut self,
    ports: &Ports,
    register: Register,
    value: u32,
  ) -> Result<(), Never>;

  fn read_memory<Value: DmaValue>(&mut self, memory: &Dma, offset: u64) -> Result<Value, Never>;

  fn write_memory<Value: DmaValue>(
    &mut self,
    memory: &mut Dma,
    offset: u64,
    value: Value,
  ) -> Result<(), Never>;
}

pub(super) struct LocalDeviceAccess;

impl LocalDeviceAccess {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl DeviceAccess for LocalDeviceAccess {
  fn read_register(&mut self, ports: &Ports, register: Register) -> Result<u32, Never> {
    ports.read_local(register)
  }

  fn write_register(
    &mut self,
    ports: &Ports,
    register: Register,
    value: u32,
  ) -> Result<(), Never> {
    ports.write_local(register, value)
  }

  fn read_memory<Value: DmaValue>(&mut self, memory: &Dma, offset: u64) -> Result<Value, Never> {
    memory.read_local(offset)
  }

  fn write_memory<Value: DmaValue>(
    &mut self,
    memory: &mut Dma,
    offset: u64,
    value: Value,
  ) -> Result<(), Never> {
    memory.write_local(offset, value)
  }
}

#[derive(Clone, Copy)]
pub(super) enum Register {
  DeviceFeatures,
  GuestFeatures,
  QueuePage,
  QueueSize,
  QueueSelect,
  QueueNotify,
  Status,
  ConfigVector,
  QueueVector,
}

impl Register {
  fn offset(self) -> Result<u16, Never> {
    Ok(match self {
      Self::DeviceFeatures => 0,
      Self::GuestFeatures => 4,
      Self::QueuePage => 8,
      Self::QueueSize => 12,
      Self::QueueSelect => 14,
      Self::QueueNotify => 16,
      Self::Status => 18,
      Self::ConfigVector => 20,
      Self::QueueVector => 22,
    })
  }
}

impl Ports {
  #[must_use]
  pub(super) fn read<Dependency: DeviceAccess>(
    &self,
    register: Register,
  ) -> impl Effect<u32, Never, Dependency> {
    move |access: &mut Dependency| access.read_register(self, register)
  }

  #[must_use]
  pub(super) fn write<Dependency: DeviceAccess>(
    &self,
    register: Register,
    value: u32,
  ) -> impl Effect<(), Never, Dependency> {
    move |access: &mut Dependency| access.write_register(self, register, value)
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  allow(
    explicit058_contain_unsafe,
    reason = "these methods issue port access at the register's required width"
  )
)]
impl Ports {
  fn read_local(&self, register: Register) -> Result<u32, Never> {
    let Ok(offset) = register.offset();
    let port = self.0.saturating_add(offset);

    // SAFETY: the boot driver validates the device BAR and its usable port range before enabling port access.
    Ok(unsafe {
      match register {
        Register::DeviceFeatures | Register::GuestFeatures | Register::QueuePage => {
          let value: u32;
          asm!("in eax, dx", in("dx") port, out("eax") value, options(nostack, preserves_flags));
          value
        }
        Register::QueueSize
        | Register::QueueSelect
        | Register::QueueNotify
        | Register::ConfigVector
        | Register::QueueVector => {
          let value: u16;
          asm!("in ax, dx", in("dx") port, out("ax") value, options(nostack, preserves_flags));
          u32::from(value)
        }
        Register::Status => {
          let value: u8;
          asm!("in al, dx", in("dx") port, out("al") value, options(nostack, preserves_flags));
          u32::from(value)
        }
      }
    })
  }

  fn write_local(&self, register: Register, value: u32) -> Result<(), Never> {
    let Ok(offset) = register.offset();
    let port = self.0.saturating_add(offset);
    let [low, high, _, _] = value.to_le_bytes();

    // SAFETY: the boot driver validates the BAR, and all values supplied fit their register width.
    unsafe {
      match register {
        Register::DeviceFeatures | Register::GuestFeatures | Register::QueuePage => {
          asm!("out dx, eax", in("dx") port, in("eax") value, options(nostack, preserves_flags));
        }
        Register::QueueSize
        | Register::QueueSelect
        | Register::QueueNotify
        | Register::ConfigVector
        | Register::QueueVector => {
          let half = u16::from_le_bytes([low, high]);
          asm!("out dx, ax", in("dx") port, in("ax") half, options(nostack, preserves_flags));
        }
        Register::Status => {
          asm!("out dx, al", in("dx") port, in("al") low, options(nostack, preserves_flags));
        }
      }
    }

    Ok(())
  }
}

pub(super) struct Dma(pub(super) u64);

pub(super) trait DmaValue: Copy {}

impl DmaValue for u8 {}

impl DmaValue for u16 {}

impl DmaValue for u32 {}

impl DmaValue for SectorData {}

impl DmaValue for ReadHeader {}

impl DmaValue for Descriptor {}

impl Dma {
  #[must_use]
  pub(super) fn fill<Dependency: DeviceAccess>(
    &mut self,
    pattern: u32,
  ) -> impl Effect<(), Never, Dependency> {
    move |access: &mut Dependency| {
      for word in 0..DMA_BYTES.div_euclid(4) {
        let Ok(()) = self.write(word.saturating_mul(4), pattern).run(access);
      }

      Ok(())
    }
  }

  #[must_use]
  pub(super) fn filled_with<Dependency: DeviceAccess>(
    &self,
    pattern: u32,
  ) -> impl Effect<Option<()>, Never, Dependency> {
    move |access: &mut Dependency| {
      for word in 0..DMA_BYTES.div_euclid(4) {
        let Ok(value) = self
          .read::<u32, Dependency>(word.saturating_mul(4))
          .run(access);

        match Equality::from(value == pattern) {
          Equality::Equal => {}
          Equality::Unequal => return Ok(None),
        }
      }

      Ok(Some(()))
    }
  }

  #[must_use]
  pub(super) fn read<Value: DmaValue, Dependency: DeviceAccess>(
    &self,
    offset: u64,
  ) -> impl Effect<Value, Never, Dependency> {
    move |access: &mut Dependency| access.read_memory(self, offset)
  }

  #[must_use]
  pub(super) fn write<Value: DmaValue, Dependency: DeviceAccess>(
    &mut self,
    offset: u64,
    value: Value,
  ) -> impl Effect<(), Never, Dependency> {
    move |access: &mut Dependency| access.write_memory(self, offset, value)
  }

  pub(super) fn address(&self, offset: u64) -> Result<u64, Never> {
    Ok(self.0.saturating_add(offset))
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the x86-64 DMA address is converted at the pointer boundary"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "reading device-owned memory needs a volatile load"
    )
  )]
  fn read_local<Value: DmaValue>(&self, offset: u64) -> Result<Value, Never> {
    let Ok(address) = self.address(offset);
    let pointer = usize::from_le_bytes(address.to_le_bytes());

    // SAFETY: the driver supplies initialized, in-bounds, aligned DMA fields. DmaValue has only integer wire layouts.
    Ok(unsafe { ptr::with_exposed_provenance::<Value>(pointer).read_volatile() })
  }

  #[cfg_attr(
    dylint_lib = "explicit051_no_machine_width",
    expect(
      explicit051_no_machine_width,
      reason = "the x86-64 DMA address is converted at the pointer boundary"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "publishing a device descriptor uses a volatile store"
    )
  )]
  fn write_local<Value: DmaValue>(&mut self, offset: u64, value: Value) -> Result<(), Never> {
    let Ok(address) = self.address(offset);
    let pointer = usize::from_le_bytes(address.to_le_bytes());

    // SAFETY: each offset selects a suitably aligned field within the owned DMA allocation. The driver writes only fields currently owned by the CPU.
    unsafe { ptr::with_exposed_provenance_mut::<Value>(pointer).write_volatile(value) };

    Ok(())
  }
}
