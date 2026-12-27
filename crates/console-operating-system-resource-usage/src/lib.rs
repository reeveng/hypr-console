//! Current system-wide resource observations supplied by the operating system.
//!
//! A reading can be absent while the provider collects its first sample or
//! when the hardware lacks a source for that measurement. Processor usage can
//! use the interval since the provider's previous sample.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_arithmetic::{Percent, Portion};
use console_core_computer_concepts::ByteCount;
use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
  pub used: ByteCount,
  pub total: ByteCount,
}

impl Memory {
  pub fn usage(self) -> Result<Option<Percent>, Never> {
    Percent::ratio(Portion {
      used: self.used.0,
      total: self.total.0,
    })
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
  pub processor: Option<Percent>,
  pub memory: Option<Memory>,
  pub graphics: Option<Percent>,
  pub swap: Option<Memory>,
}

pub trait ResourceUsage {
  fn usage(&mut self) -> Result<Usage, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn usage<Provider: ResourceUsage + ?Sized>() -> impl Effect<Usage, Never, Provider> {
  |provider: &mut Provider| provider.usage()
}
