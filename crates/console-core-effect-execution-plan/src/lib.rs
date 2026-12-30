//! Run a fallback only for explicitly recoverable failures after the first scope closes.

#![forbid(unsafe_code)]

use console_core_effect_runtime::Effect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
  Stop,
  Fallback,
}

#[must_use = "this effect does nothing until it is run"]
pub fn fallback<A, E, R>(
  first: Effect<A, E, R>,
  decide: impl Fn(&E) -> Decision + Send + Sync + 'static,
  next: Effect<A, E, R>,
) -> Effect<A, E, R>
where
  A: Send + 'static,
  E: Clone + Send + Sync + 'static,
  R: Send + Sync + 'static,
{
  first.catch_error(move |failure| match decide(&failure) {
    Decision::Fallback => next.clone(),
    Decision::Stop => Effect::fail(move || failure.clone()),
  })
}
