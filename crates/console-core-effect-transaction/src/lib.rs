//! Commit changes to one exclusively borrowed, fixed-size state as a unit.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

#[doc = "Only changes to the supplied state are transactional. Keep I/O outside"]
#[doc = "the turn and return requested work as data to execute after commit."]
#[doc = "The caller provides one stack-sized copy of the state per nested turn."]
#[must_use = "this effect does nothing until it is run"]
pub fn atomic<S: Copy, T, E>(turn: impl Effect<T, E, S>) -> impl Effect<T, E, S> {
  move |state: &mut S| {
    let mut staged = *state;
    let answer = turn.run(&mut staged)?;
    *state = staged;
    Ok(answer)
  }
}
