//! Only the bootstrap processor runs tasks in this generation.
#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_operating_system_processor_budget::{ProcessorBudget, worker_limit};
use core::num::NonZeroU32;

pub struct BootstrapProcessor;

impl ProcessorBudget for BootstrapProcessor {
  fn worker_limit(&self) -> Result<NonZeroU32, Never> {
    Ok(NonZeroU32::MIN)
  }
}
