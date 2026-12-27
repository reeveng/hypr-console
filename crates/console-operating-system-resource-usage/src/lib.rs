//! Current system-wide resource observations supplied by the operating system.
//!
//! A reading can be absent while the provider collects its first sample or
//! when the hardware lacks a source for that measurement. Processor usage can
//! use the interval since the provider's previous sample.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_computer_concepts::ByteCount;
use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Percent(u8);

impl Percent {
  pub const fn of(whole_percent: u8) -> Result<Option<Self>, Never> {
    Ok(match whole_percent {
      0..=100 => Some(Self(whole_percent)),
      101..=u8::MAX => None,
    })
  }

  pub const fn get(self) -> Result<u8, Never> {
    Ok(self.0)
  }

  pub fn ratio(portion: Portion) -> Result<Option<Self>, Never> {
    let bounded = u128::from(portion.used.min(portion.total));
    let capacity = u128::from(portion.total);
    let rounded = bounded
      .within_limits_multiply(100)
      .within_limits_add(capacity.div_euclid(2));
    let whole = match rounded.checked_div(capacity) {
      Some(whole) => whole,
      None => return Ok(None),
    };

    match u8::try_from(whole) {
      Ok(percent) => Self::of(percent),
      Err(_outside_percentage_range) => Ok(None),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Portion {
  pub used: u64,
  pub total: u64,
}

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
