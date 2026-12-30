//! Track one scoped child. Replacement signals the previous child to stop.

#![forbid(unsafe_code)]

use console_core_effect_fiber::Fiber;
use console_core_state_machine::{Never, portable::Effect};

#[derive(Default)]
pub struct Handle<A, E>(Option<Fiber<A, E>>);

impl<A, E> Handle<A, E> {
  pub const EMPTY: Self = Self(None);

  #[must_use = "this effect does nothing until it is run"]
  pub fn install(child: Fiber<A, E>) -> impl Effect<(), Never, Self> {
    move |slot: &mut Self| {
      let Ok(()) = Self::clear().run(slot);
      slot.0 = Some(child);
      Ok(())
    }
  }

  #[doc = "Transfer the right to join without requesting cancellation."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn take() -> impl Effect<Option<Fiber<A, E>>, Never, Self> {
    |slot: &mut Self| Ok(slot.0.take())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn clear() -> impl Effect<(), Never, Self> {
    |slot: &mut Self| match slot.0.take() {
      Some(child) => child.interrupt(),
      None => Ok(()),
    }
  }
}

impl<A, E> Drop for Handle<A, E> {
  fn drop(&mut self) {
    let Ok(()) = Self::clear().run(self);
  }
}
