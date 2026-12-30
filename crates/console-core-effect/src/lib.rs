//! Typed failures and the scoped effects used by Console services.
//!
//! Use [`portable::Effect`] for operations that borrow their inputs or run in the
//! kernel. Compose recipes with `map`, `and_then`, or `pipe`, then supply the
//! provider to `run`. Use [`portable::SingleEffectMachine::program`] to lift
//! a machine and its interpreter into a recipe. A bounded run returns the
//! pending transition for [`portable::SingleEffectMachine::resume`].
//!
//! A service trait describes the operations a program needs. A
//! [`portable::Layer`] constructs its provider. Compose layers with `then`
//! and call `provide` once around the program to share one acquisition. Use
//! [`portable::service`] for named roles in a larger environment. These
//! operations use static dispatch and need no allocator or executor.
//!
//! The root [`Layer`] supports explicit synchronous cleanup with an [`Exit`]
//! when release can also fail. Hosted `AsyncLayer` constructors share the
//! runtime's scope, so their finalizers run after the children stop.
//!
//! A [`stream::pump`] drives a [`pull::Pull`] into a [`sink::Sink`] for a
//! bounded turn. Use [`transaction::atomic`] to stage local updates before
//! committing a machine's state. Run external work after commit.
//!
//! The `host` feature adds reusable async recipes, scoped children, and a
//! runtime clock. A pipeline can set one inherited concurrency limit for
//! multiple collections. Each collection admits work as slots free up and
//! returns values in input order after child cleanup.
//!
//! ```
//! # #[cfg(feature = "host")]
//! # {
//! use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
//! use core::num::NonZeroU32;
//! use console_core_effect::{Concurrency, Effect, Exit, Runtime};
//!
//! let recipes = Effect::<u32, &'static str>::for_each(
//!   vec![1_u32, 2, 3],
//!   Concurrency::Inherit,
//!   |value| Effect::succeed(value.within_limits_multiply(2)),
//! )
//! .pipe(|work| work.with_concurrency(NonZeroU32::MIN.within_limits_add(1)));
//!
//! assert!(matches!(Runtime::default().run(recipes, ()),
//!   Exit::Success(values) if values == [2, 4, 6]));
//! # }
//! ```

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_failures::{Audience, Classification, Classified, Recovery};

pub use console_core_effect_context::service_bundle;
pub mod portable;
pub use console_core_effect_iteration::{Step, iterate_effect, iterate_effect_with};
pub use console_core_effect_supervisor::{StopReason, Supervisor, Worker, WorkerEvent};

pub mod reconnect {
  pub use console_core_effect_reconnect::*;
}

pub use reconnect::{Wait, retry_scheduled};

pub use console_core_schedules::{Policy, Schedule};

pub use console_program_lifetime::layer::{Context, Layer, Merged};
#[cfg(feature = "host")]
pub use console_program_lifetime::threads::{Fiber, Scope, ScopeStatus};
pub use console_program_lifetime::{Cause, Defect, Exit, Resource, acquire_release};
#[cfg(feature = "host")]
pub use console_waiting::clock::{Clock, LiveClock, TestClock};

#[cfg(feature = "host")]
pub use async_effect::{AsyncLayer, Concurrency, Effect, Runtime};

mod platform_services;
pub use platform_services::*;

mod observation;
pub use observation::*;

mod time_and_recovery;
pub use time_and_recovery::*;

mod channels;
pub use channels::*;

mod resources;
pub use resources::*;

mod execution;
pub use execution::*;
