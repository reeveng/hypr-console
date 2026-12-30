//! A versioned codec always emits the current format. The supplied upgrade
//! function handles older inputs explicitly. Future versions are refused.

use super::{Identity, Never, Schema, ToOwned};
use core::{borrow::Borrow, cmp::Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision<T> {
  pub version: u32,
  pub data: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionError<E> {
  Future(u32),
  Invalid(E),
}

pub type Migration<S> = fn(
  u32,
  &<S as Schema>::Encoded,
  &mut <S as Schema>::Requirements,
) -> Result<<S as Schema>::Value, <S as Schema>::Error>;

pub struct Versioned<S: Schema> {
  pub version: u32,
  pub schema: S,
  pub migrate: Migration<S>,
}

impl<S: Schema> Schema for Versioned<S>
where
  <S::Encoded as ToOwned>::Owned: Clone,
{
  type Value = S::Value;
  type Encoded = Revision<<S::Encoded as ToOwned>::Owned>;
  type Requirements = S::Requirements;
  type Description = Revision<S::Description>;
  type Error = VersionError<S::Error>;

  fn equivalence_of_valid(
    &self,
    left: &S::Value,
    right: &S::Value,
  ) -> Result<super::Equivalence, Never>
  where
    S::Value: PartialEq,
  {
    self.schema.equivalence_of_valid(left, right)
  }

  fn order_of_valid(
    &self,
    left: &S::Value,
    right: &S::Value,
  ) -> Result<core::cmp::Ordering, Never>
  where
    S::Value: Ord,
  {
    self.schema.order_of_valid(left, right)
  }

  fn describe(&self) -> Result<Self::Description, Never> {
    let Ok(data) = self.schema.describe();
    Ok(Revision {
      version: self.version,
      data,
    })
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    self.schema.check(value).map_err(VersionError::Invalid)
  }

  fn read(
    &self,
    input: &Self::Encoded,
    context: &mut S::Requirements,
  ) -> Result<S::Value, Self::Error> {
    let data = input.data.borrow();
    let Ok(order) = Identity::<u32>::SCHEMA.compare(&input.version, &self.version);

    match order {
      Ordering::Equal => self
        .schema
        .read(data, context)
        .map_err(VersionError::Invalid),
      Ordering::Less => {
        (self.migrate)(input.version, data, context).map_err(VersionError::Invalid)
      }
      Ordering::Greater => Err(VersionError::Future(input.version)),
    }
  }

  fn write(
    &self,
    value: &S::Value,
    context: &mut S::Requirements,
  ) -> Result<Self::Encoded, Self::Error> {
    let data = self
      .schema
      .write(value, context)
      .map_err(VersionError::Invalid)?;
    Ok(Revision {
      version: self.version,
      data,
    })
  }
}
