//! Provide a keyed local service through a layer while retaining its lease.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_layer::{Layer, effect};
use console_core_effect_reference_counted_map::{Failure, Lease, Leases};
use console_core_state_machine::portable::Effect;

#[doc = "The supplied program may retain a lease. Its last owner retires the service."]
#[must_use = "this effect does nothing until it is run"]
pub fn select<K: Eq, T, const N: usize, E, R: ?Sized>(
  services: &mut Leases<K, T, N>,
  key: K,
  authorize: impl Effect<(), E, R>,
  build: impl Effect<T, E, R>,
) -> impl Layer<Lease<T>, Failure<E>, R> {
  effect(services.lease(key, authorize, build))
}
