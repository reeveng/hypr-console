//! Query and set supported battery charge ceilings through a provider.
//! Use a battery identifier from the same provider's adjustable limits.

use alloc::vec::Vec;

pub use console_core_battery::charge_limit::Limit;
use console_core_never::Never;

use crate::Effect;

pub trait ChargeLimits {
  type Error: core::error::Error;

  fn adjustable_limits(&mut self) -> Result<Vec<Limit>, Never>;

  fn set_limit(&mut self, battery: &str, value: u8) -> Result<(), Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn available<Provider: ChargeLimits>() -> impl Effect<Vec<Limit>, Never, Provider> {
  Provider::adjustable_limits
}

#[must_use = "this effect does nothing until it is run"]
pub fn set<Provider: ChargeLimits>(
  battery: &str,
  value: u8,
) -> impl Effect<(), Provider::Error, Provider> {
  move |service: &mut Provider| service.set_limit(battery, value)
}
