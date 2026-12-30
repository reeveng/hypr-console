//! Opaque by default, including in derived diagnostic output.
#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;
use core::fmt;

pub struct Redacted<T>(T);

impl<T> Redacted<T> {
  pub fn new(value: T) -> Result<Self, console_core_state_machine::Never> {
    Ok(Self(value))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn use_with<P: ?Sized, A, E>(
    &self,
    authorize: impl Effect<(), E, P>,
    consume: impl FnOnce(&T, &mut P) -> Result<A, E>,
  ) -> impl Effect<A, E, P> {
    move |provider: &mut P| {
      authorize.run(provider)?;
      consume(&self.0, provider)
    }
  }
}

impl<T> fmt::Display for Redacted<T> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str("[redacted]")
  }
}

impl<T> fmt::Debug for Redacted<T> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, out)
  }
}
