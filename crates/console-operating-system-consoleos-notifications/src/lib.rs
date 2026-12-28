//! Deliver a notification to the granted session output with no shell or process lookup.

#![no_std]
#![forbid(unsafe_code)]

use console_program_contract::services::Notifications;

pub struct Output<F>(pub F);

impl<T, E, F: FnMut(&T) -> Result<(), E>> Notifications<T> for Output<F> {
  type Error = E;

  fn notify(&mut self, notification: &T) -> Result<(), E> {
    (self.0)(notification)
  }
}
