//! Capture or stream a command using the supplied process capability.
#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

pub trait Process<Command, Answer> {
  type Error;

  fn capture(&mut self, command: &Command) -> Result<Answer, Self::Error>;

  fn stream(&mut self, command: &Command) -> Result<Answer, Self::Error>;
}

#[must_use = "run the effect to capture the command result"]
pub fn capture<Command, Answer, P: Process<Command, Answer> + ?Sized>(
  command: &Command,
) -> impl Effect<Answer, P::Error, P> {
  move |provider: &mut P| provider.capture(command)
}

#[must_use = "run the effect to stream the command output"]
pub fn stream<Command, Answer, P: Process<Command, Answer> + ?Sized>(
  command: &Command,
) -> impl Effect<Answer, P::Error, P> {
  move |provider: &mut P| provider.stream(command)
}
