//! Replace a live RAII service only after acquiring its successor.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

#[doc = "Retire the old service after committing the new one. Use an explicit"]
#[doc = "resource scope instead if retirement itself can fail."]
#[must_use = "this effect does nothing until it is run"]
pub fn refresh<T, E, R: ?Sized>(
  current: &mut T,
  acquire: impl Effect<T, E, R>,
) -> impl Effect<(), E, R> {
  move |provider: &mut R| {
    let next = acquire.run(provider)?;
    drop(core::mem::replace(current, next));
    Ok(())
  }
}
