//! Decode pulled inputs using the existing schema's effect and refinement checks.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_channel::{Failure, transform_next};
use console_core_effect_pull::{Pull, Take};
pub use console_core_schema::{Choices, Equivalence, Identity, Schema, Variant};
use console_core_state_machine::portable::Effect;
use core::borrow::Borrow;

pub struct Decode<S, C> {
  pub source: S,
  pub schema: C,
}

impl<R: ?Sized, S: Pull<R>, C: Schema<Requirements = R>> Pull<R> for Decode<S, C>
where
  S::Item: Borrow<C::Encoded>,
{
  type Item = C::Value;
  type Error = Failure<S::Error, C::Error>;

  fn pull(&mut self) -> impl Effect<Take<C::Value>, Self::Error, R> {
    let schema = &self.schema;
    transform_next(&mut self.source, move |encoded, provider| {
      schema.decode_effect(encoded.borrow()).run(provider)
    })
  }
}
