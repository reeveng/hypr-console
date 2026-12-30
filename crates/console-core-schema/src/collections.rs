//! Lists preserve order, sets normalize duplicates and maps retain their
//! keys. Each failure identifies the original index or key.

use super::{Never, Schema, ToOwned};
use alloc::{
  collections::{BTreeMap, BTreeSet},
  string::String,
  vec::Vec,
};
use core::borrow::Borrow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At<K, E> {
  pub at: K,
  pub error: E,
}

pub struct List<S>(pub S);

pub struct Set<S>(pub S);

#[doc = "A string-keyed table whose entries own their encoded representation."]
#[doc = "For example, `Map(List(Integer(1..=3)))` reads each `Vec<String>` as a borrowed slice."]
pub struct Map<S>(pub S);

fn checked<'a, S: Schema>(
  schema: &S,
  values: impl Iterator<Item = &'a S::Value>,
) -> Result<(), At<u64, S::Error>>
where
  S::Value: 'a,
{
  for (at, value) in (0u64..).zip(values) {
    schema.check(value).map_err(|error| At { at, error })?;
  }

  Ok(())
}

fn decoded<S: Schema<Encoded = str>, C: FromIterator<S::Value>>(
  schema: &S,
  items: &[String],
  context: &mut S::Requirements,
) -> Result<C, At<u64, S::Error>> {
  let mut output = Vec::with_capacity(items.len());

  for (at, raw) in (0u64..).zip(items) {
    let value = schema
      .read(raw, context)
      .map_err(|error| At { at, error })?;
    schema.check(&value).map_err(|error| At { at, error })?;
    output.push(value);
  }

  Ok(output.into_iter().collect())
}

fn encoded<'a, S: Schema<Encoded = str>>(
  schema: &S,
  values: impl Iterator<Item = &'a S::Value>,
  context: &mut S::Requirements,
) -> Result<Vec<String>, At<u64, S::Error>>
where
  S::Value: 'a,
{
  let mut output = Vec::new();

  for (at, value) in (0u64..).zip(values) {
    let text = schema
      .write(value, context)
      .map_err(|error| At { at, error })?;
    output.push(text);
  }

  Ok(output)
}

impl<S: Schema<Encoded = str>> Schema for List<S> {
  type Value = Vec<S::Value>;
  type Encoded = [String];
  type Requirements = S::Requirements;
  type Description = S::Description;
  type Error = At<u64, S::Error>;

  fn describe(&self) -> Result<Self::Description, Never> {
    self.0.describe()
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    checked(&self.0, value.iter())
  }

  fn read(
    &self,
    items: &[String],
    context: &mut S::Requirements,
  ) -> Result<Self::Value, Self::Error> {
    decoded(&self.0, items, context)
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<Vec<String>, Self::Error> {
    encoded(&self.0, value.iter(), context)
  }
}

impl<S: Schema<Encoded = str>> Schema for Set<S>
where
  S::Value: Ord,
{
  type Value = BTreeSet<S::Value>;
  type Encoded = [String];
  type Requirements = S::Requirements;
  type Description = S::Description;
  type Error = At<u64, S::Error>;

  fn describe(&self) -> Result<Self::Description, Never> {
    self.0.describe()
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    checked(&self.0, value.iter())
  }

  fn read(
    &self,
    items: &[String],
    context: &mut S::Requirements,
  ) -> Result<Self::Value, Self::Error> {
    decoded(&self.0, items, context)
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<Vec<String>, Self::Error> {
    encoded(&self.0, value.iter(), context)
  }
}

impl<S: Schema> Schema for Map<S>
where
  <S::Encoded as ToOwned>::Owned: Clone,
{
  type Value = BTreeMap<String, S::Value>;
  type Encoded = BTreeMap<String, <S::Encoded as ToOwned>::Owned>;
  type Requirements = S::Requirements;
  type Description = S::Description;
  type Error = At<String, S::Error>;

  fn describe(&self) -> Result<Self::Description, Never> {
    self.0.describe()
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    for (key, entry) in value {
      self.0.check(entry).map_err(|error| At {
        at: key.clone(),
        error,
      })?;
    }

    Ok(())
  }

  fn read(
    &self,
    items: &Self::Encoded,
    context: &mut S::Requirements,
  ) -> Result<Self::Value, Self::Error> {
    let mut output = BTreeMap::new();

    for (key, raw) in items {
      let value = self.0.read(raw.borrow(), context).map_err(|error| At {
        at: key.clone(),
        error,
      })?;
      output.insert(key.clone(), value);
    }

    Ok(output)
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<Self::Encoded, Self::Error> {
    let mut output = BTreeMap::new();

    for (key, entry) in value {
      let raw = self.0.write(entry, context).map_err(|error| At {
        at: key.clone(),
        error,
      })?;
      output.insert(key.clone(), raw);
    }

    Ok(output)
  }
}
