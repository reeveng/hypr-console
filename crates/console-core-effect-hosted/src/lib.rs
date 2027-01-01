//! Hosted effects provide reusable async recipes, scoped children, and a
//! runtime clock. A pipeline can set one inherited concurrency limit for
//! multiple collections. Each collection admits work as slots free up and
//! returns values in input order after child cleanup.
//!
//! ```
//! use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
//! use core::num::NonZeroU32;
//! use console_core_effect_hosted::{Concurrency, Effect, Exit, Runtime};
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
//! ```

#![forbid(unsafe_code)]

pub use async_effect::{AsyncLayer, Concurrency, Effect, Runtime};
pub use console_core_effect::*;
pub use console_program_lifetime::threads::{Fiber, Scope, ScopeStatus};
pub use console_operating_system_waiting::clock::{Clock, LiveClock, TestClock};

pub mod async_effect {
  pub use console_core_effect_runtime::*;
}

pub mod fiber_diagnostics {
  pub use console_core_effect_fiber_diagnostics::*;
}

pub mod fiber_handle {
  pub use console_core_effect_fiber_handle::*;
}

pub mod fiber_map {
  pub use console_core_effect_fiber_map::*;
}

pub mod fiber_set {
  pub use console_core_effect_fiber_set::*;
}

pub mod managed_runtime {
  pub use console_core_effect_managed_runtime::*;
}

pub mod platform_runtime {
  pub use console_core_effect_platform_runtime::*;
}

pub mod standard_input_output {
  pub use console_core_effect_standard_input_output::*;
}

pub mod synchronized_reference {
  pub use console_core_effect_synchronized_reference::*;
}

pub mod layer_memoization {
  pub use console_core_effect_layer_memoization::*;
}

pub mod pool {
  pub use console_core_effect_pool::*;
}

pub mod execution_plan {
  pub use console_core_effect_execution_plan::*;
}
