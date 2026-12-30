//! Run a short operation with one of a fixed set of caller-owned services.

#![forbid(unsafe_code)]

use console_core_effect_synchronized_reference::Mutex;
use console_core_state_machine::portable::Effect;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Busy,
  Use(E),
}

#[doc = "Try each slot once. The guard returns the service on either outcome."]
#[doc = "Providers own recovery of any state changed before a failed operation."]
#[must_use = "this effect does nothing until it is run"]
pub fn borrow<'a, S: 'a, T, E>(
  work: impl Effect<T, E, S>,
) -> impl Effect<T, Failure<E>, &'a [Mutex<S>]> {
  move |services: &mut &'a [Mutex<S>]| {
    let mut service = services
      .iter()
      .find_map(Mutex::try_lock)
      .ok_or(Failure::Busy)?;
    work.run(&mut service).map_err(Failure::Use)
  }
}
