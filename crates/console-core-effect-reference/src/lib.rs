//! Read and replace a caller-owned value through portable effects.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_state_machine::portable::Effect;

#[must_use = "this effect does nothing until it is run"]
pub fn get<T: Copy>() -> impl Effect<T, Never, T> {
  |value: &mut T| Ok(*value)
}

#[must_use = "this effect does nothing until it is run"]
pub fn replace<T>(next: T) -> impl Effect<T, Never, T> {
  move |value: &mut T| Ok(core::mem::replace(value, next))
}

#[doc = "A rejected update leaves the original in place."]
#[must_use = "this effect does nothing until it is run"]
pub fn modify<T, A, E>(change: impl FnOnce(&T) -> Result<(T, A), E>) -> impl Effect<A, E, T> {
  move |value: &mut T| {
    let (next, answer) = change(value)?;
    *value = next;
    Ok(answer)
  }
}
