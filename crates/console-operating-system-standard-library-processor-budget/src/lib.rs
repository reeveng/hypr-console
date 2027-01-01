//! Recommend the worker count reported by the host thread provider.

#![cfg(any(unix, windows))]
#![forbid(unsafe_code)]

use core::num::NonZeroU32;

use console_operating_system_workers::{HostWorkers, Workers};
use console_core_never::Never;
use console_operating_system_processor_budget::ProcessorBudget;

pub struct StandardLibraryProcessorBudget;

impl ProcessorBudget for StandardLibraryProcessorBudget {
  fn worker_limit(&self) -> Result<NonZeroU32, Never> {
    HostWorkers::default().parallelism()
  }
}
