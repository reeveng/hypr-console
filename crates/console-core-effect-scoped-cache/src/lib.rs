//! Limit a cache of RAII resources to the lifetime of one program.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_cache::Cache;
use console_core_state_machine::portable::Effect;

#[doc = "The fixed table and all remaining values drop before the caller observes"]
#[doc = "success or failure. Use explicit resource scopes for fallible release."]
#[must_use = "this effect does nothing until it is run"]
pub fn scoped<K: Eq, V, const N: usize, P: ?Sized, A, E>(
  body: impl FnOnce(&mut Cache<K, V, N>, &mut P) -> Result<A, E>,
) -> impl Effect<A, E, P> {
  move |provider: &mut P| {
    let mut cache = Cache::EMPTY;
    body(&mut cache, provider)
  }
}
