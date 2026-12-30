//! Executable schema laws usable by examples, ordinary tests and Kani harnesses.
use super::{Codec, Equivalence, Identity, Schema};
use core::borrow::Borrow;

#[derive(Debug, PartialEq, Eq)]
pub enum Violation<E> {
  Invalid(E),
  ChangedValue,
  ChangedEncoding,
  InconsistentOrder,
}

#[doc = "Validate both values once, then check order reversal and agreement with equality."]
pub fn order_agreement<S: Schema>(
  schema: &S,
  left: &S::Value,
  right: &S::Value,
) -> Result<(), Violation<S::Error>>
where
  S::Value: Ord,
{
  use core::cmp::Ordering::{Equal, Greater, Less};

  schema.check(left).map_err(Violation::Invalid)?;
  schema.check(right).map_err(Violation::Invalid)?;
  let Ok(forward) = schema.order_of_valid(left, right);
  let Ok(backward) = schema.order_of_valid(right, left);
  let Ok(first) = schema.equivalence_of_valid(left, right);
  let Ok(second) = schema.equivalence_of_valid(right, left);

  match (forward, backward, first, second) {
    (Equal, Equal, Equivalence::Equal, Equivalence::Equal)
    | (Less, Greater, Equivalence::Different, Equivalence::Different)
    | (Greater, Less, Equivalence::Different, Equivalence::Different) => Ok(()),
    _ => Err(Violation::InconsistentOrder),
  }
}

pub fn round_trip<S: Codec>(schema: &S, value: &S::Value) -> Result<(), Violation<S::Error>>
where
  S::Value: PartialEq,
{
  let encoded = schema.encode(value).map_err(Violation::Invalid)?;
  let decoded = schema
    .decode(encoded.borrow())
    .map_err(Violation::Invalid)?;
  let comparison = schema
    .equivalent(value, &decoded)
    .map_err(Violation::Invalid)?;

  match comparison {
    Equivalence::Equal => Ok(()),
    Equivalence::Different => Err(Violation::ChangedValue),
  }
}

pub fn idempotent<S: Codec>(schema: &S, input: &S::Encoded) -> Result<(), Violation<S::Error>>
where
  S::Encoded: PartialEq,
{
  let value = schema.decode(input).map_err(Violation::Invalid)?;
  let once = schema.encode(&value).map_err(Violation::Invalid)?;
  let decoded = schema.decode(once.borrow()).map_err(Violation::Invalid)?;
  let twice = schema.encode(&decoded).map_err(Violation::Invalid)?;
  let canonical: &S::Encoded = once.borrow();
  let repeated: &S::Encoded = twice.borrow();
  let Ok(relation) = Identity::<&S::Encoded>::SCHEMA.equivalent(&canonical, &repeated);

  match relation {
    Equivalence::Equal => Ok(()),
    Equivalence::Different => Err(Violation::ChangedEncoding),
  }
}
