//! Typed failures and the scoped effects used by Console services.
//! Synchronous layers and scheduled retries use caller-supplied services.
//! The host feature adds structured async effects, clocks, and scoped worker threads.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_failures::{Audience, Classification, Classified, Recovery};

mod supervisor;
pub use console_core_reconnect::Wait;
pub use console_core_state_machine::portable;
pub use supervisor::{StopReason, Supervisor, WorkerEvent};

#[cfg_attr(
  dylint_lib = "explicit106_no_import_alias",
  allow(
    explicit106_no_import_alias,
    reason = "the facade exports the typed Schedule driver as retry while the reconnect crate retains its existing retry function"
  )
)]
pub use console_core_reconnect::retry_scheduled as retry;
pub use console_core_schedules::Schedule;
pub use console_program_lifetime::layer::{Context, Layer, Merged};
#[cfg(feature = "host")]
pub use console_program_lifetime::threads::{Fiber, Scope, ScopeStatus};
pub use console_program_lifetime::{Cause, Defect, Exit, Resource, acquire_release};
#[cfg(feature = "host")]
pub use console_waiting::clock::{Clock, LiveClock, TestClock};

#[cfg(feature = "host")]
extern crate std;

#[cfg(feature = "host")]
pub mod async_effect;
#[cfg(feature = "host")]
pub use async_effect::{AsyncLayer, Effect, Runtime};
