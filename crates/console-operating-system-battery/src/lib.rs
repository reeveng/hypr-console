//! Ask a provider for the current system battery and power source.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod charge_limit;

pub use console_core_battery::{Charge, Mains, PowerSource};
use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

pub trait Battery {
  fn charge(&mut self) -> Result<Charge, Never>;

  #[doc = "Report the external supply directly. Return `Mains::NothingToAsk` if"]
  #[doc = "there is no reading. The caller decides whether that permits its work."]
  fn mains(&mut self) -> Result<Mains, Never>;

  fn power_source(&mut self) -> Result<PowerSource, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn charge<Provider: Battery + ?Sized>() -> impl Effect<Charge, Never, Provider> {
  |provider: &mut Provider| provider.charge()
}

#[must_use = "this effect does nothing until it is run"]
pub fn mains<Provider: Battery + ?Sized>() -> impl Effect<Mains, Never, Provider> {
  |provider: &mut Provider| provider.mains()
}

#[must_use = "this effect does nothing until it is run"]
pub fn power_source<Provider: Battery + ?Sized>() -> impl Effect<PowerSource, Never, Provider> {
  |provider: &mut Provider| provider.power_source()
}
