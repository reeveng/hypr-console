//! Inspect a scoped child's progress without taking its exit.

#![forbid(unsafe_code)]

pub use console_core_effect_fiber::Status;
use console_core_effect_fiber::{Fiber, status};
use console_core_state_machine::{Never, portable::Effect};

#[must_use = "this effect does nothing until it is run"]
pub fn observe<'a, A: 'a, E: 'a>() -> impl Effect<Status, Never, &'a Fiber<A, E>> {
  |child: &mut &'a Fiber<A, E>| status(child)
}
