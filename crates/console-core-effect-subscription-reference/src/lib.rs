//! A current value with bounded observation of each committed update.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_publish_subscribe::Broadcast;
use console_core_effect_queue::Refused;
use console_core_effect_take::Take;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy)]
pub struct Subscription<T, const READERS: usize, const DEPTH: usize> {
  value: T,
  changes: Broadcast<T, READERS, DEPTH>,
}

impl<T: Copy, const READERS: usize, const DEPTH: usize> Subscription<T, READERS, DEPTH> {
  pub fn new(value: T) -> Result<Self, Refused<T>> {
    let mut changes = Broadcast::EMPTY;
    Broadcast::publish(value).run(&mut changes)?;
    Ok(Self { value, changes })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn set(next: T) -> impl Effect<(), Refused<T>, Self> {
    move |state: &mut Self| {
      Broadcast::publish(next).run(&mut state.changes)?;
      state.value = next;
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn get() -> impl Effect<T, Never, Self> {
    |state: &mut Self| Ok(state.value)
  }

  pub fn receive(
    &mut self,
    reader: u32,
  ) -> Result<Option<impl Effect<Take<T>, Never, ()>>, Never> {
    self.changes.receive(reader)
  }
}
