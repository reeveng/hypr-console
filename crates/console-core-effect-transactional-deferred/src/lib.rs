//! One-shot completion staged with the rest of a transaction.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::{Never, portable::Effect};

#[derive(Clone, Copy, Default)]
pub struct Reply<T>(Option<T>);

impl<T: Copy> Reply<T> {
  pub const PENDING: Self = Self(None);

  #[must_use = "this effect does nothing until it is run"]
  pub fn set_once(value: T) -> impl Effect<(), T, Self> {
    move |reply: &mut Self| {
      reply.0.is_none().then_some(()).ok_or(value)?;
      reply.0 = Some(value);
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn poll() -> impl Effect<Option<T>, Never, Self> {
    |reply: &mut Self| Ok(reply.0)
  }
}
