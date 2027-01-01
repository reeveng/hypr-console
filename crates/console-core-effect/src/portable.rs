//! Single-use effects and service layers for borrowed inputs and freestanding targets.
//!
//! Use [`Effect::provide`] to bind a service and [`Effect::requiring`] to select
//! a field of a larger environment. A [`Layer::provide`] call constructs the
//! service once for the whole program. All defer work until [`Effect::run`].
//!
//! Use [`Provides`] when callers should name a role without knowing which
//! field implements it. Each tag selects one statically typed borrow.
//! [`service_bundle!`](crate::service_bundle) declares the fields and their
//! role mappings together. A program needs only the roles it uses.
//!
//! ```compile_fail,E0277
//! use console_core_effect::portable::{Effect, Provides, service, service_bundle};
//! struct Display;
//! struct Journal;
//! service_bundle! {
//!   struct Outputs {
//!     screen: String => Display,
//!   }
//! }
//! fn record<R: Provides<Journal, Service = String>>() -> impl Effect<(), (), R> {
//!   service(Journal, |_: &mut String| Ok(()))
//! }
//! let _ = record::<Outputs>();
//! ```

pub use crate::service_bundle;
pub use console_core_never::Never;
pub use console_core_state_machine::portable::*;
pub use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Queued, RestorableMachine, Service,
  SingleEffectMachine, SingleTransition, bounded, handoff, refresh, sequence,
};

pub use console_core_effect_context::{Provides, service};

pub mod layer {
  pub use console_core_effect_layer::*;
}

pub use console_core_effect_layer::Layer;
pub use console_core_effect_scope::{ScopeError, using};
