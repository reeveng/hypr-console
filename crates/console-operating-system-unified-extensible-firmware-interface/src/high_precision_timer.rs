//! Scoped 64-bit high precision event timer shared by the console and IPC trials.
use crate::acpi;
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_state_machine::portable::Effect;

#[derive(Debug)]
pub(crate) struct Unavailable;

enum Register {
  Capabilities,
  Configuration,
  Counter,
}

impl Register {
  fn offset(self) -> Result<u64, Never> {
    Ok(match self {
      Self::Capabilities => 0,
      Self::Configuration => 0x10,
      Self::Counter => 0xf0,
    })
  }
}

const ENABLED: u64 = 1;
const COUNTER_64_BIT: u64 = 1 << 13;

#[derive(Clone, Copy)]
pub(crate) struct Counter {
  base: u64,
  femtoseconds: u64,
}

impl Counter {
  #[must_use = "supply the timer hardware to perform this operation"]
  pub(crate) fn sample() -> impl Effect<u64, Never, Self> {
    |counter: &mut Self| counter.read(Register::Counter)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "a checked HPET register is read through the firmware identity mapping"
    )
  )]
  fn read(self, register: Register) -> Result<u64, Never> {
    let Ok(offset) = register.offset();
    let address = self.base.wrapping_add(offset);
    let Ok(location) = index(address);
    let pointer = core::ptr::with_exposed_provenance::<u64>(location);

    // SAFETY: the checked ACPI table locates this identity-mapped HPET page.
    // SAFETY REVIEW: owner=HPET driver | bounds=one aligned word in the ACPI register window | lifetime=during timer observation | synchronization=volatile read on boot processor
    Ok(unsafe { pointer.read_volatile() })
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the timing effect temporarily owns the validated HPET configuration register"
    )
  )]
  fn configure(self, configuration: u64) -> Result<(), Never> {
    let Ok(offset) = Register::Configuration.offset();
    let address = self.base.wrapping_add(offset);
    let Ok(location) = index(address);
    let pointer = core::ptr::with_exposed_provenance_mut::<u64>(location);

    // SAFETY: the clock owner holds the bootstrap processor and restores this
    // HPET configuration on exit. The address names the aligned register.
    // SAFETY REVIEW: owner=HPET driver | bounds=one aligned configuration word | lifetime=saved configuration restored on exit | synchronization=single boot CPU writer
    unsafe { pointer.write_volatile(configuration) };

    Ok(())
  }

  pub(crate) fn elapsed_ns(self, ticks: u64) -> Result<u64, Unavailable> {
    let elapsed = u128::from(ticks).within_limits_multiply(u128::from(self.femtoseconds));
    u64::try_from(elapsed.div_euclid(1_000_000)).map_err(|_| Unavailable)
  }
}

pub(crate) struct Clock {
  pub(crate) counter: Counter,
  configuration: u64,
}

impl Clock {
  #[must_use = "supply the timer hardware to perform this operation"]
  pub(crate) fn start() -> impl Effect<Self, Unavailable, acpi::Root> {
    |hardware_description: &mut acpi::Root| Self::start_from_tables(hardware_description)
  }

  fn start_from_tables(hardware_description: &mut acpi::Root) -> Result<Self, Unavailable> {
    let address = acpi::high_precision_event_timer_address()
      .run(hardware_description)
      .map_err(|_| Unavailable)?;
    let base = address.ok_or(Unavailable)?;
    let _end = base.checked_add(4095).ok_or(Unavailable)?;
    let mut counter = Counter {
      base,
      femtoseconds: 0,
    };
    let Ok(capabilities) = counter.read(Register::Capabilities);
    counter.femtoseconds = capabilities.wrapping_shr(32);

    match (capabilities & COUNTER_64_BIT, counter.femtoseconds) {
      (1.., 1..=100_000_000) => {}
      (0, _) | (_, 0 | 100_000_001..) => return Err(Unavailable),
    }

    let Ok(configuration) = counter.read(Register::Configuration);
    let Ok(()) = counter.configure(configuration | ENABLED);

    Ok(Self {
      counter,
      configuration,
    })
  }
}

impl Drop for Clock {
  fn drop(&mut self) {
    let Ok(()) = self.counter.configure(self.configuration);
  }
}
