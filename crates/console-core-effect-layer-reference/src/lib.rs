//! Supply a replaceable service as a borrowed portable layer.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_layer::{Layer, succeed};
use console_core_effect_scoped_reference::refresh;
use console_core_state_machine::portable::Effect;

pub struct Current<S>(pub S);

impl<S> Current<S> {
  #[doc = "Only the current borrow is available to the program. Replacement"]
  #[doc = "requires exclusive access after all earlier borrows have ended."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn layer<E>(&mut self) -> impl Layer<&mut S, E> {
    succeed(&mut self.0)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn reload<R: ?Sized, E>(&mut self, build: impl Effect<S, E, R>) -> impl Effect<(), E, R> {
    refresh(&mut self.0, build)
  }
}
