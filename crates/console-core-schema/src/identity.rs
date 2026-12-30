//! A typed value whose representation is already its decoded form.

use super::{Never, Schema};
use core::marker::PhantomData;

pub struct Identity<T>(PhantomData<fn() -> T>);

impl<T> Identity<T> {
  pub const SCHEMA: Self = Self(PhantomData);
}

impl<T: Clone> Schema for Identity<T> {
  type Value = T;
  type Encoded = T;
  type Requirements = ();
  type Error = Never;
  type Description = ();

  fn describe(&self) -> Result<(), Never> {
    Ok(())
  }

  fn check(&self, _: &T) -> Result<(), Never> {
    Ok(())
  }

  fn read(&self, input: &T, _: &mut ()) -> Result<T, Never> {
    Ok(input.clone())
  }

  fn write(&self, value: &T, _: &mut ()) -> Result<T, Never> {
    Ok(value.clone())
  }
}
