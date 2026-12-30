//! A schema relates a decoded value to an encoded representation. Its
//! requirements are supplied only when a conversion effect runs. Guards
//! inspect the decoded domain without consulting those services.

#![doc = include_str!("../README.md")]
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod catalog;
mod choices;
mod collections;
mod composition;
mod dependent;
mod export;
mod identity;
pub mod laws;
mod numbers;
#[cfg(kani)]
mod proofs;
mod record;
#[cfg(test)]
mod relation_tests;
mod selection;
#[cfg(feature = "snapshots")]
mod snapshot;
mod structure;
#[cfg(test)]
mod tests;
mod text;
pub mod traversal;
mod versioned;

use alloc::{borrow::ToOwned, string::String};
use console_core_never::Never;
use core::{any::Any, borrow::Borrow};

pub use catalog::Catalog;
pub use choices::{Choices, Unknown, Variant};
pub use collections::{At, List, Map, Set};
pub use composition::{
  Alternatives, Annotated, Conversion, Either, Optional, Refine, Sentinel, SentinelError,
  Transform, Union, WithDefault,
};
pub use console_core_state_machine::portable::Effect;
pub use dependent::Dependent;
pub use identity::Identity;
pub use numbers::{Integer, InvalidInteger, Unsigned};
pub use record::{Assignments, RecordError, Struct};
pub use selection::{Selection, first_by_key, select_first, unique_by_key};
#[cfg(feature = "snapshots")]
pub use snapshot::Snapshot;
pub use structure::{
  Domain, DrawError, Entries, Generation, InvalidShape, Property, Shape, Structural,
};
pub use text::Text;
pub use versioned::{Migration, Revision, VersionError, Versioned};

#[derive(Debug, PartialEq, Eq)]
pub enum Rejected<E> {
  WrongValueType,
  WrongEncodedType,
  Invalid(E),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Membership {
  Member,
  Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Equivalence {
  Equal,
  Different,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TranslationError<Source, Target, Mapping = Never> {
  Decode(Source),
  Convert(Mapping),
  Encode(Target),
}

pub trait Schema {
  type Value;
  type Encoded: ?Sized + ToOwned;
  type Requirements: ?Sized;
  type Error;
  type Description;

  fn describe(&self) -> Result<Self::Description, Never>;

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error>;

  #[doc = "Conversion hooks. Use the effect constructors below to enforce the"]
  #[doc = "output refinement on both sides of a transformation."]
  fn read(
    &self,
    encoded: &Self::Encoded,
    context: &mut Self::Requirements,
  ) -> Result<Self::Value, Self::Error>;

  fn write(
    &self,
    value: &Self::Value,
    context: &mut Self::Requirements,
  ) -> Result<<Self::Encoded as ToOwned>::Owned, Self::Error>;

  #[must_use = "run the conversion with its requirements"]
  fn decode_effect(
    &self,
    encoded: &Self::Encoded,
  ) -> impl Effect<Self::Value, Self::Error, Self::Requirements> {
    move |context: &mut Self::Requirements| {
      let value = self.read(encoded, context)?;
      self.check(&value)?;
      Ok(value)
    }
  }

  #[must_use = "run the conversion with its requirements"]
  fn encode_effect(
    &self,
    value: &Self::Value,
  ) -> impl Effect<<Self::Encoded as ToOwned>::Owned, Self::Error, Self::Requirements> {
    move |context: &mut Self::Requirements| {
      self.check(value)?;
      self.write(value, context)
    }
  }

  #[doc = "Read and validate the source, convert once, then validate and write the target."]
  #[doc = "Both schemas borrow the same provider. A rejected step stops the operation."]
  #[must_use = "run the translation with its provider"]
  fn translate_effect<T, E>(
    &self,
    encoded: &Self::Encoded,
    target: &T,
    convert: impl FnOnce(Self::Value) -> Result<T::Value, E>,
  ) -> impl Effect<
    <T::Encoded as ToOwned>::Owned,
    TranslationError<Self::Error, T::Error, E>,
    Self::Requirements,
  >
  where
    T: Schema<Requirements = Self::Requirements>,
  {
    move |context: &mut Self::Requirements| {
      let value = self
        .decode_effect(encoded)
        .run(context)
        .map_err(TranslationError::Decode)?;
      let converted = convert(value).map_err(TranslationError::Convert)?;
      target
        .encode_effect(&converted)
        .run(context)
        .map_err(TranslationError::Encode)
    }
  }

  fn validate<'a>(&self, unknown: &'a dyn Any) -> Result<&'a Self::Value, Rejected<Self::Error>>
  where
    Self::Value: 'static,
  {
    let value = unknown
      .downcast_ref::<Self::Value>()
      .ok_or(Rejected::WrongValueType)?;
    self.check(value).map_err(Rejected::Invalid)?;
    Ok(value)
  }

  fn asserts(&self, unknown: &dyn Any) -> Result<(), Rejected<Self::Error>>
  where
    Self::Value: 'static,
  {
    self.validate(unknown).map(|_| ())
  }

  fn is(&self, unknown: &dyn Any) -> Result<Membership, Never>
  where
    Self::Value: 'static,
  {
    Ok(match self.asserts(unknown) {
      Ok(()) => Membership::Member,
      Err(Rejected::WrongEncodedType | Rejected::WrongValueType | Rejected::Invalid(_)) => {
        Membership::Outside
      }
    })
  }

  #[doc = "Accept the owned representation or a static borrow, e.g. String or"]
  #[doc = "a string literal for str. A borrowed slice can use decode_effect directly."]
  #[must_use = "run the conversion with its requirements"]
  fn decode_unknown(
    &self,
    unknown: &dyn Any,
  ) -> impl Effect<Self::Value, Rejected<Self::Error>, Self::Requirements>
  where
    Self::Encoded: 'static,
    <Self::Encoded as ToOwned>::Owned: 'static,
  {
    move |context: &mut Self::Requirements| {
      let encoded = match unknown.downcast_ref::<<Self::Encoded as ToOwned>::Owned>() {
        Some(owned) => owned.borrow(),
        None => {
          let borrowed = unknown
            .downcast_ref::<&Self::Encoded>()
            .ok_or(Rejected::WrongEncodedType)?;
          *borrowed
        }
      };

      self
        .decode_effect(encoded)
        .map_error(Rejected::Invalid)
        .run(context)
    }
  }

  #[must_use = "run the conversion with its requirements"]
  fn encode_unknown(
    &self,
    unknown: &dyn Any,
  ) -> impl Effect<<Self::Encoded as ToOwned>::Owned, Rejected<Self::Error>, Self::Requirements>
  where
    Self::Value: 'static,
  {
    move |context: &mut Self::Requirements| {
      let value = unknown
        .downcast_ref::<Self::Value>()
        .ok_or(Rejected::WrongValueType)?;
      self
        .encode_effect(value)
        .map_error(Rejected::Invalid)
        .run(context)
    }
  }

  #[doc = "Domain order for values already checked by this schema. Override alongside"]
  #[doc = "equivalence_of_valid when the domain has its own notion of equality."]
  fn order_of_valid(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> Result<core::cmp::Ordering, Never>
  where
    Self::Value: Ord,
  {
    Ok(left.cmp(right))
  }

  #[doc = "Use in equivalence_of_valid when domain order also defines equality."]
  fn equivalence_from_order(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> Result<Equivalence, Never>
  where
    Self::Value: Ord,
  {
    let Ok(order) = self.order_of_valid(left, right);
    Identity::<core::cmp::Ordering>::SCHEMA.equivalent(&order, &core::cmp::Ordering::Equal)
  }

  #[doc = "Equality policy for two checked values. Use equivalent at input boundaries."]
  #[cfg_attr(
    dylint_lib = "explicit019_no_if",
    expect(
      explicit019_no_if,
      reason = "PartialEq reports exactly the equality relation as a bool. This primitive implements that relation for schema values without requiring an order."
    )
  )]
  fn equivalence_of_valid(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> Result<Equivalence, Never>
  where
    Self::Value: PartialEq,
  {
    Ok(match left == right {
      true => Equivalence::Equal,
      false => Equivalence::Different,
    })
  }

  #[doc = "Compare two ordered streams of previously checked values using this schema."]
  #[doc = "Stops at the first mismatch or unequal length without collecting either stream."]
  fn equivalence_of_valid_sequence<'a>(
    &self,
    left: impl IntoIterator<Item = &'a Self::Value>,
    right: impl IntoIterator<Item = &'a Self::Value>,
  ) -> Result<Equivalence, Never>
  where
    Self::Value: PartialEq + 'a,
  {
    let mut remaining = right.into_iter();

    for value in left {
      let other = match remaining.next() {
        Some(other) => other,
        None => return Ok(Equivalence::Different),
      };

      match self.equivalence_of_valid(value, other) {
        Ok(Equivalence::Equal) => {}
        Ok(Equivalence::Different) => return Ok(Equivalence::Different),
      }
    }

    Ok(match remaining.next() {
      Some(_) => Equivalence::Different,
      None => Equivalence::Equal,
    })
  }

  #[doc = "Order checked values by their domain order, independent of their encodings."]
  fn compare(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> Result<core::cmp::Ordering, Self::Error>
  where
    Self::Value: Ord,
  {
    self.check(left)?;
    self.check(right)?;
    let Ok(order) = self.order_of_valid(left, right);
    Ok(order)
  }

  fn equivalent(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> Result<Equivalence, Self::Error>
  where
    Self::Value: PartialEq,
  {
    self.check(left)?;
    self.check(right)?;

    let Ok(relation) = self.equivalence_of_valid(left, right);
    Ok(relation)
  }

  #[must_use = "run to check both values and compare them in domain order"]
  fn compare_effect(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> impl Effect<core::cmp::Ordering, Self::Error, Self::Requirements>
  where
    Self::Value: Ord,
  {
    move |_: &mut Self::Requirements| self.compare(left, right)
  }

  #[must_use = "run to check both values and apply the schema's equivalence"]
  fn equivalent_effect(
    &self,
    left: &Self::Value,
    right: &Self::Value,
  ) -> impl Effect<Equivalence, Self::Error, Self::Requirements>
  where
    Self::Value: PartialEq,
  {
    move |_: &mut Self::Requirements| self.equivalent(left, right)
  }

  #[doc = "Produce a value only for equivalent inputs. Invalid inputs return the schema error."]
  fn when_equivalent<T>(
    &self,
    left: &Self::Value,
    right: &Self::Value,
    produce: impl FnOnce() -> T,
  ) -> Result<Option<T>, Self::Error>
  where
    Self::Value: PartialEq,
  {
    let relation = self.equivalent(left, right)?;
    Ok(match relation {
      Equivalence::Equal => Some(produce()),
      Equivalence::Different => None,
    })
  }

  #[doc = "Check the expected value before reading. A different valid value yields absence."]
  #[must_use = "run the conversion with its requirements"]
  fn decode_matching_effect(
    &self,
    encoded: &Self::Encoded,
    expected: &Self::Value,
  ) -> impl Effect<Option<Self::Value>, Self::Error, Self::Requirements>
  where
    Self::Value: PartialEq,
  {
    move |context: &mut Self::Requirements| {
      self.check(expected)?;
      let decoded = self.decode_effect(encoded).run(context)?;
      let Ok(relation) = self.equivalence_of_valid(&decoded, expected);

      Ok(match relation {
        Equivalence::Equal => Some(decoded),
        Equivalence::Different => None,
      })
    }
  }

  #[doc = "Select the first minimum in domain order. Check each key once in row order."]
  #[must_use = "run the selection to borrow the minimum row"]
  fn minimum_by_key<'a, Row, K: Borrow<Self::Value>>(
    &self,
    rows: &'a [Row],
    key: impl Fn(&'a Row) -> K,
  ) -> impl Effect<Option<&'a Row>, Self::Error, Self::Requirements>
  where
    Self::Value: Ord,
  {
    selection::extreme(self, rows, key, selection::Extreme::Minimum)
  }

  #[doc = "Select the last maximum in domain order. Check each key once in row order."]
  #[must_use = "run the selection to borrow the maximum row"]
  fn maximum_by_key<'a, Row, K: Borrow<Self::Value>>(
    &self,
    rows: &'a [Row],
    key: impl Fn(&'a Row) -> K,
  ) -> impl Effect<Option<&'a Row>, Self::Error, Self::Requirements>
  where
    Self::Value: Ord,
  {
    selection::extreme(self, rows, key, selection::Extreme::Maximum)
  }

  #[doc = "Borrow the first equivalent value, preserving its original representation."]
  #[must_use = "run the lookup to borrow the selected value"]
  fn first_in<'a>(
    &self,
    values: &'a [Self::Value],
    wanted: &Self::Value,
  ) -> impl Effect<Option<&'a Self::Value>, Self::Error, Self::Requirements>
  where
    Self::Value: PartialEq,
  {
    self.first_by_key(values, wanted, core::convert::identity)
  }

  #[doc = "Validate the requested key once and each inspected key in row order."]
  #[must_use = "run the lookup to borrow the selected row"]
  fn first_by_key<'a, Row, K: Borrow<Self::Value>>(
    &self,
    rows: &'a [Row],
    wanted: &Self::Value,
    key: impl Fn(&'a Row) -> K,
  ) -> impl Effect<Option<&'a Row>, Self::Error, Self::Requirements>
  where
    Self::Value: PartialEq,
  {
    selection::lookup(self, rows, wanted, key, selection::Matches::First)
      .map(|found| found.map(|(_, row)| row))
  }

  #[doc = "Find the zero-based position using the same validation and equality as first_by_key."]
  #[must_use = "run the lookup to get the selected position"]
  fn position_by_key<'a, Row, K: Borrow<Self::Value>>(
    &self,
    rows: &'a [Row],
    wanted: &Self::Value,
    key: impl Fn(&'a Row) -> K,
  ) -> impl Effect<Option<u64>, Self::Error, Self::Requirements>
  where
    Self::Value: PartialEq,
  {
    selection::lookup(self, rows, wanted, key, selection::Matches::First)
      .map(|found| found.map(|(position, _)| position))
  }

  #[doc = "Stop at the second equivalent key. An ambiguous key selects no row."]
  #[must_use = "run the lookup to borrow the unique row"]
  fn unique_by_key<'a, Row, K: Borrow<Self::Value>>(
    &self,
    rows: &'a [Row],
    wanted: &Self::Value,
    key: impl Fn(&'a Row) -> K,
  ) -> impl Effect<Option<&'a Row>, Self::Error, Self::Requirements>
  where
    Self::Value: PartialEq,
  {
    selection::lookup(self, rows, wanted, key, selection::Matches::Unique)
      .map(|found| found.map(|(_, row)| row))
  }
}

#[doc = "Convenient synchronous interpreters for schemas with no services."]
pub trait Codec: Schema<Requirements = ()> {
  #[doc = "Translate between representations of the same checked value."]
  fn translate<T: Codec<Value = Self::Value>>(
    &self,
    encoded: &Self::Encoded,
    target: &T,
  ) -> Result<<T::Encoded as ToOwned>::Owned, TranslationError<Self::Error, T::Error>> {
    self.translate_with(encoded, target, Ok)
  }

  #[doc = "Apply a one-way domain conversion between the two codecs' checks."]
  fn translate_with<T: Codec, E>(
    &self,
    encoded: &Self::Encoded,
    target: &T,
    convert: impl FnOnce(Self::Value) -> Result<T::Value, E>,
  ) -> Result<<T::Encoded as ToOwned>::Owned, TranslationError<Self::Error, T::Error, E>> {
    self.translate_effect(encoded, target, convert).run(&mut ())
  }

  fn decode(&self, encoded: &Self::Encoded) -> Result<Self::Value, Self::Error> {
    self.decode_effect(encoded).run(&mut ())
  }

  fn encode(
    &self,
    value: &Self::Value,
  ) -> Result<<Self::Encoded as ToOwned>::Owned, Self::Error> {
    self.encode_effect(value).run(&mut ())
  }

  fn decode_or(
    &self,
    encoded: Option<&Self::Encoded>,
    default: Self::Value,
  ) -> Result<Self::Value, Self::Error> {
    match encoded {
      Some(present) => self.decode(present),
      None => {
        self.check(&default)?;
        Ok(default)
      }
    }
  }
}

impl<S: Schema<Requirements = ()>> Codec for S {}
