//! Closed integer ranges share the same validation for decoded and saved values.

use super::{Domain, Never, Schema, Shape, Structural};
use alloc::string::{String, ToString};
use core::ops::RangeInclusive;

#[derive(Clone, Debug)]
pub struct Integer(pub RangeInclusive<i32>);

#[derive(Clone, Debug)]
pub struct Unsigned(pub RangeInclusive<u32>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidInteger {
  Syntax,
  OutOfRange,
}

impl Schema for Integer {
  type Value = i32;
  type Encoded = str;
  type Requirements = ();
  type Error = InvalidInteger;
  type Description = RangeInclusive<i32>;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.0.clone())
  }

  fn check(&self, value: &i32) -> Result<(), InvalidInteger> {
    self
      .0
      .contains(value)
      .then_some(())
      .ok_or(InvalidInteger::OutOfRange)
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<i32, InvalidInteger> {
    encoded.trim().parse().map_err(|_| InvalidInteger::Syntax)
  }

  fn write(&self, value: &i32, _: &mut ()) -> Result<String, InvalidInteger> {
    Ok(value.to_string())
  }
}

impl Structural for Integer {
  fn shape(&self) -> Result<Shape, Never> {
    Ok(Shape::Scalar(Domain::Integer {
      min: *self.0.start(),
      max: *self.0.end(),
    }))
  }
}

impl Schema for Unsigned {
  type Value = u32;
  type Encoded = str;
  type Requirements = ();
  type Error = InvalidInteger;
  type Description = RangeInclusive<u32>;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.0.clone())
  }

  fn check(&self, value: &u32) -> Result<(), InvalidInteger> {
    self
      .0
      .contains(value)
      .then_some(())
      .ok_or(InvalidInteger::OutOfRange)
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<u32, InvalidInteger> {
    encoded.trim().parse().map_err(|_| InvalidInteger::Syntax)
  }

  fn write(&self, value: &u32, _: &mut ()) -> Result<String, InvalidInteger> {
    Ok(value.to_string())
  }
}
