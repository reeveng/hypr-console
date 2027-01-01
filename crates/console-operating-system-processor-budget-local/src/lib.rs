//! Select a worker budget provider for the target operating system.
//! The `cores` effect supplies its limit as a budget for hosted worker pools.

#![cfg(any(unix, windows))]
#![forbid(unsafe_code)]

use core::num::NonZeroU32;

use console_operating_system_workers::Cores;
use console_core_never::Never;
use console_operating_system_processor_budget::{Effect, ProcessorBudget, worker_limit};

pub struct SystemProcessorBudget;

impl SystemProcessorBudget {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl ProcessorBudget for SystemProcessorBudget {
  fn worker_limit(&self) -> Result<NonZeroU32, Never> {
    cfg_select! {
      target_os = "linux" => console_operating_system_linux_processor_budget::LinuxProcessorBudget.worker_limit(),
      _ => console_operating_system_standard_library_processor_budget::StandardLibraryProcessorBudget.worker_limit(),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn cores() -> impl Effect<Cores, Never, SystemProcessorBudget> {
  |provider: &mut SystemProcessorBudget| {
    let Ok(limit) = worker_limit().run(provider);

    Cores::limited(limit)
  }
}
