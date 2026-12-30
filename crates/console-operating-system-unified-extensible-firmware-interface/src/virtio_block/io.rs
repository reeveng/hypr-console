//! Shared typed PCI port and volatile DMA accesses. The boot allocator
//! keeps DMA pages reserved until the guest exits.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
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
    effect.provide_service(Self).run(&mut ())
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
pub(super) struct Register {
  offset: u16,
  width: Width,
}

#[derive(Clone, Copy)]
enum Width {
  Byte,
  Half,
  Word,
}

impl Register {
  pub(super) const DEVICE_FEATURES: Self = Self {
    offset: 0,
    width: Width::Word,
  };
  pub(super) const GUEST_FEATURES: Self = Self {
    offset: 4,
    width: Width::Word,
  };
  pub(super) const QUEUE_PAGE: Self = Self {
    offset: 8,
    width: Width::Word,
  };
  pub(super) const QUEUE_SIZE: Self = Self {
    offset: 12,
    width: Width::Half,
  };
  pub(super) const QUEUE_SELECT: Self = Self {
    offset: 14,
    width: Width::Half,
  };
  pub(super) const QUEUE_NOTIFY: Self = Self {
    offset: 16,
    width: Width::Half,
  };
  pub(super) const STATUS: Self = Self {
    offset: 18,
    width: Width::Byte,
  };
  pub(super) const CONFIG_VECTOR: Self = Self {
    offset: 20,
    width: Width::Half,
  };
  pub(super) const QUEUE_VECTOR: Self = Self {
    offset: 22,
    width: Width::Half,
  };
}

impl Ports {
  #[must_use = "provide device access to perform this transfer"]
  pub(super) fn read<Dependency: DeviceAccess>(
    &self,
    register: Register,
  ) -> impl Effect<u32, Never, Dependency> {
    move |access: &mut Dependency| access.read_register(self, register)
  }

  #[must_use = "provide device access to perform this transfer"]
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
    let port = self.0.within_limits_add(register.offset);

    // SAFETY: the boot driver validates the BAR or fixed board port range before enabling port access.
    // SAFETY REVIEW: owner=boot device driver | bounds=one width-selected register in validated port range | lifetime=bound device session | synchronization=synchronous port input
    Ok(unsafe {
      match register.width {
        Width::Word => {
          let value: u32;
          asm!("in eax, dx", in("dx") port, out("eax") value, options(nostack, preserves_flags));
          value
        }
        Width::Half => {
          let value: u16;
          asm!("in ax, dx", in("dx") port, out("ax") value, options(nostack, preserves_flags));
          u32::from(value)
        }
        Width::Byte => {
          let value: u8;
          asm!("in al, dx", in("dx") port, out("al") value, options(nostack, preserves_flags));
          u32::from(value)
        }
      }
    })
  }

  fn write_local(&self, register: Register, value: u32) -> Result<(), Never> {
    let port = self.0.within_limits_add(register.offset);
    let [low, high, _, _] = value.to_le_bytes();

    // SAFETY: the boot driver validates the BAR or fixed board ports, and all values supplied fit their register width.
    // SAFETY REVIEW: owner=boot device driver | bounds=one width-selected register in validated port range | lifetime=bound device session | synchronization=synchronous port output
    unsafe {
      match register.width {
        Width::Word => {
          asm!("out dx, eax", in("dx") port, in("eax") value, options(nostack, preserves_flags));
        }
        Width::Half => {
          let half = u16::from_le_bytes([low, high]);
          asm!("out dx, ax", in("dx") port, in("ax") half, options(nostack, preserves_flags));
        }
        Width::Byte => {
          asm!("out dx, al", in("dx") port, in("al") low, options(nostack, preserves_flags));
        }
      }
    }

    Ok(())
  }
}

pub(super) struct Dma(pub(super) u64);

const _: () = assert!(core::mem::size_of::<*const u8>() == core::mem::size_of::<u64>());

pub(super) trait DmaValue: Copy {}

impl DmaValue for u8 {}

impl DmaValue for u16 {}

impl DmaValue for u32 {}

impl DmaValue for SectorData {}

#[cfg(feature = "native-network")]
impl DmaValue for crate::virtio_network::Frame {}

impl DmaValue for ReadHeader {}

impl DmaValue for Descriptor {}

impl Dma {
  #[must_use = "provide device access to perform this transfer"]
  pub(super) fn fill<Dependency: DeviceAccess>(
    &mut self,
    pattern: u32,
  ) -> impl Effect<(), Never, Dependency> {
    move |access: &mut Dependency| {
      for word in 0..DMA_BYTES.div_euclid(4) {
        let Ok(()) = self
          .write(word.within_limits_multiply(4), pattern)
          .run(access);
      }

      Ok(())
    }
  }

  #[must_use = "provide device access to perform this transfer"]
  pub(super) fn filled_with<Dependency: DeviceAccess>(
    &self,
    pattern: u32,
  ) -> impl Effect<Option<()>, Never, Dependency> {
    move |access: &mut Dependency| {
      for word in 0..DMA_BYTES.div_euclid(4) {
        let Ok(value) = self
          .read::<u32, Dependency>(word.within_limits_multiply(4))
          .run(access);

        match Equality::from(value == pattern) {
          Equality::Equal => {}
          Equality::Unequal => return Ok(None),
        }
      }

      Ok(Some(()))
    }
  }

  #[must_use = "provide device access to perform this transfer"]
  pub(super) fn read<Value: DmaValue, Dependency: DeviceAccess>(
    &self,
    offset: u64,
  ) -> impl Effect<Value, Never, Dependency> {
    move |access: &mut Dependency| access.read_memory(self, offset)
  }

  #[must_use = "provide device access to perform this transfer"]
  pub(super) fn write<Value: DmaValue, Dependency: DeviceAccess>(
    &mut self,
    offset: u64,
    value: Value,
  ) -> impl Effect<(), Never, Dependency> {
    move |access: &mut Dependency| access.write_memory(self, offset, value)
  }

  pub(super) fn address(&self, offset: u64) -> Result<u64, Never> {
    Ok(self.0.within_limits_add(offset))
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "reading device-owned memory needs a volatile load"
    )
  )]
  fn read_local<Value: DmaValue>(&self, offset: u64) -> Result<Value, Never> {
    let Ok(address) = self.address(offset);
    let Ok(pointer) = console_core_number_conversion::index(address);

    // SAFETY: the driver supplies initialized, in-bounds, aligned DMA fields. DmaValue has only integer wire layouts.
    // SAFETY REVIEW: owner=DMA queue driver | bounds=initialized aligned integer field inside arena | lifetime=while descriptor memory is retained | synchronization=volatile load after device ownership check
    Ok(unsafe { ptr::with_exposed_provenance::<Value>(pointer).read_volatile() })
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "publishing a device descriptor uses a volatile store"
    )
  )]
  fn write_local<Value: DmaValue>(&mut self, offset: u64, value: Value) -> Result<(), Never> {
    let Ok(address) = self.address(offset);
    let Ok(pointer) = console_core_number_conversion::index(address);

    // SAFETY: each offset selects a suitably aligned field within the owned DMA allocation. The driver writes only fields currently owned by the CPU.
    // SAFETY REVIEW: owner=DMA queue driver | bounds=aligned field inside reserved buffer | lifetime=before publication to device | synchronization=volatile store by CPU owner
    unsafe { ptr::with_exposed_provenance_mut::<Value>(pointer).write_volatile(value) };

    Ok(())
  }
}

#[cfg(feature = "installed-generation")]
impl Register {
  pub(super) const MIXER_MASTER: Self = Self {
    offset: 2,
    width: Width::Half,
  };
  pub(super) const MIXER_PCM: Self = Self {
    offset: 0x18,
    width: Width::Half,
  };
  pub(super) const PLAYBACK_LIST: Self = Self {
    offset: 0x10,
    width: Width::Word,
  };
  pub(super) const PLAYBACK_CURRENT: Self = Self {
    offset: 0x14,
    width: Width::Byte,
  };
  pub(super) const PLAYBACK_LAST: Self = Self {
    offset: 0x15,
    width: Width::Byte,
  };
  pub(super) const PLAYBACK_CONTROL: Self = Self {
    offset: 0x1b,
    width: Width::Byte,
  };

  pub(super) const SELECT_BRIDGE: Self = Self {
    offset: 16,
    width: Width::Word,
  };
  pub(super) const EJECT_REQUEST: Self = Self {
    offset: 4,
    width: Width::Word,
  };
  pub(super) const EJECT_SLOT: Self = Self {
    offset: 8,
    width: Width::Word,
  };

  pub(super) const PM1_STATUS: Self = Self {
    offset: 0,
    width: Width::Half,
  };
  pub(super) const PM1_ENABLE: Self = Self {
    offset: 2,
    width: Width::Half,
  };

  pub(super) const PIT_CHANNEL_TWO: Self = Self {
    offset: 2,
    width: Width::Byte,
  };
  pub(super) const PIT_MODE: Self = Self {
    offset: 3,
    width: Width::Byte,
  };
  pub(super) const SPEAKER_GATE: Self = Self {
    offset: 0,
    width: Width::Byte,
  };
}
