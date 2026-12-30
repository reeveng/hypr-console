//! Each accepted item can stop the upstream driver before its next pull.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Demand {
  More,
  Stop,
}

pub trait Sink<T, R: ?Sized> {
  type Error;

  fn push(&mut self, value: T) -> impl Effect<Demand, Self::Error, R>;
}

impl<T, R: ?Sized, E, F: FnMut(T, &mut R) -> Result<Demand, E>> Sink<T, R> for F {
  type Error = E;

  fn push(&mut self, value: T) -> impl Effect<Demand, E, R> {
    move |services: &mut R| self(value, services)
  }
}
