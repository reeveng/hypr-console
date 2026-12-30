//! Only the bootstrap processor runs tasks in this generation.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use console_core_never::Never;
use console_core_parallel_execution::{IndependentWorkUnavailable, Serial, Worker, Workers};
pub use console_operating_system_processor_budget::{ProcessorBudget, worker_limit};
use core::num::NonZeroU32;

pub struct BootstrapProcessor;

impl ProcessorBudget for BootstrapProcessor {
  fn worker_limit(&self) -> Result<NonZeroU32, Never> {
    Ok(NonZeroU32::MIN)
  }
}

impl Workers for BootstrapProcessor {
  type StartError = IndependentWorkUnavailable;

  fn parallelism(&self) -> Result<NonZeroU32, Never> {
    self.worker_limit()
  }

  fn start(
    &self,
    name: alloc::string::String,
    work: impl FnOnce() + Send + 'static,
  ) -> Result<Worker, Self::StartError> {
    Serial.start(name, work)
  }
}
