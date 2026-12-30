//! Arm, replace, cancel or poll one pending effect using the machine's clock epoch.
#![no_std]
#![forbid(unsafe_code)]

pub use console_core_state_machine::deadline::{Deadline, Request};
use console_core_state_machine::portable::Effect;
use console_core_state_machine::{EffectDependencies, Never, SingleEffectMachine};
use console_core_time::Duration;

#[must_use = "this effect does nothing until it is run"]
pub fn update<W: EffectDependencies>(
  request: Request<Duration, W>,
) -> impl Effect<Option<W>, Never, Deadline<Duration, W>> {
  move |state: &mut Deadline<Duration, W>| Deadline::apply_to(state, request)
}

use console_core_state_machine::identity::Operation;

pub trait Clock {
  type Error;

  fn schedule(&mut self, after: Duration) -> Result<Operation, Self::Error>;

  fn cancel_deadline(&mut self, deadline: Operation) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to schedule the deadline"]
pub fn schedule<P: Clock>(after: Duration) -> impl Effect<Operation, P::Error, P> {
  move |provider: &mut P| provider.schedule(after)
}

#[must_use = "run the effect to cancel the deadline"]
pub fn cancel_deadline<P: Clock>(deadline: Operation) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.cancel_deadline(deadline)
}
