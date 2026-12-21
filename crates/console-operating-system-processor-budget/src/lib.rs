//! Ask a provider how many workers to use for a CPU-bound operation.
//! The limit includes the calling thread. A provider without a usable
//! observation can recommend a single worker.

#![no_std]
#![forbid(unsafe_code)]

use core::num::NonZeroU32;

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

pub trait ProcessorBudget {
  fn worker_limit(&self) -> Result<NonZeroU32, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn worker_limit<Provider: ProcessorBudget + ?Sized>()
-> impl Effect<NonZeroU32, Never, Provider> {
  |provider: &mut Provider| provider.worker_limit()
}
