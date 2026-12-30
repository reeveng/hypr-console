//! Attempt one serialized turn without blocking the runtime driver.

#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;
pub use console_core_synchronization::nonpoison::Mutex;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Busy,
  Turn(E),
}

#[doc = "Supply a short, synchronous turn. Use a transaction to roll back on error."]
#[must_use = "this effect does nothing until it is run"]
pub fn attempt<'a, S: 'a, T, E>(
  turn: impl Effect<T, E, S>,
) -> impl Effect<T, Failure<E>, &'a Mutex<S>> {
  move |shared: &mut &'a Mutex<S>| {
    let mut owner = shared.try_lock().ok_or(Failure::Busy)?;
    turn.run(&mut owner).map_err(Failure::Turn)
  }
}
