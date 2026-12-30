//! The decoded first value selects the schema of the second. For example,
//! a charge threshold can be bounded by a previously decoded threshold.

use super::{Effect, Either, Never, Schema, ToOwned};
use core::borrow::Borrow;

type Owned<S> = <<S as Schema>::Encoded as ToOwned>::Owned;

pub struct Dependent<A: Schema, B> {
  pub first: A,
  pub select: fn(&A::Value) -> Result<B, A::Error>,
}

impl<A, B> Schema for Dependent<A, B>
where
  A: Schema,
  B: Schema<Requirements = A::Requirements>,
  Owned<A>: Clone,
  Owned<B>: Clone,
{
  type Value = (A::Value, B::Value);
  type Encoded = (Owned<A>, Owned<B>);
  type Description = (A::Description, fn(&A::Value) -> Result<B, A::Error>);
  type Error = Either<A::Error, B::Error>;
  type Requirements = A::Requirements;

  fn describe(&self) -> Result<Self::Description, Never> {
    let Ok(first) = self.first.describe();
    Ok((first, self.select))
  }

  fn check(&self, (first, second): &Self::Value) -> Result<(), Self::Error> {
    self.first.check(first).map_err(Either::Left)?;
    let next = (self.select)(first).map_err(Either::Left)?;
    next.check(second).map_err(Either::Right)
  }

  fn read(
    &self,
    (head, tail): &Self::Encoded,
    context: &mut A::Requirements,
  ) -> Result<Self::Value, Self::Error> {
    let first = self
      .first
      .decode_effect(head.borrow())
      .run(context)
      .map_err(Either::Left)?;
    let next = (self.select)(&first).map_err(Either::Left)?;
    let second = next.read(tail.borrow(), context).map_err(Either::Right)?;
    Ok((first, second))
  }

  fn write(
    &self,
    (first, second): &Self::Value,
    context: &mut A::Requirements,
  ) -> Result<Self::Encoded, Self::Error> {
    let next = (self.select)(first).map_err(Either::Left)?;
    let head = self.first.write(first, context).map_err(Either::Left)?;
    let tail = next.write(second, context).map_err(Either::Right)?;
    Ok((head, tail))
  }
}
