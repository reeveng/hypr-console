//! A sparse record of named text codecs. Unrecognized assignments travel
//! through unchanged so older applications can edit newer configurations.
//! Each field owns its typed representation and canonical spelling.

use super::{Codec, Identity, Never, Schema, ToOwned};
use alloc::{collections::BTreeMap, string::String};

pub type Assignments = BTreeMap<String, String>;

pub struct Struct<'a, S> {
  pub fields: &'a [S],
  pub key: fn(&S) -> Result<&'static str, Never>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError<'a, S: Schema> {
  Duplicate(&'a S),
  NonCanonical(&'a S),
  Invalid(&'a S, S::Error),
}

impl<'a, S: Codec<Encoded = str>> Struct<'a, S> {
  fn canonical(&self, field: &'a S, text: &str) -> Result<String, RecordError<'a, S>> {
    let value = field
      .decode(text)
      .map_err(|error| RecordError::Invalid(field, error))?;
    field
      .encode(&value)
      .map_err(|error| RecordError::Invalid(field, error))
  }

  fn check_entry(&self, field: &'a S, stored: Option<&String>) -> Result<(), RecordError<'a, S>> {
    let text = match stored {
      Some(text) => text,
      None => return Ok(()),
    };
    let canonical = self.canonical(field, text)?;
    let Ok(valid) = Identity::<String>::SCHEMA.when_equivalent(text, &canonical, || ());
    valid.ok_or(RecordError::NonCanonical(field))
  }

  pub fn normalize(&self, mut values: Assignments) -> Result<Assignments, RecordError<'a, S>> {
    let mut keys = alloc::collections::BTreeSet::new();

    for field in self.fields {
      let Ok(key) = (self.key)(field);
      keys
        .insert(key)
        .then_some(())
        .ok_or(RecordError::Duplicate(field))?;

      let text = match values.get_mut(key) {
        Some(text) => text,
        None => continue,
      };
      let canonical = self.canonical(field, text)?;
      *text = canonical;
    }

    Ok(values)
  }
}

impl<'a, S: Codec<Encoded = str>> Schema for Struct<'a, S> {
  type Value = Assignments;
  type Encoded = Assignments;
  type Requirements = ();
  type Description = &'a [S];
  type Error = RecordError<'a, S>;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.fields)
  }

  fn check(&self, value: &Assignments) -> Result<(), Self::Error> {
    let mut keys = alloc::collections::BTreeSet::new();

    for field in self.fields {
      let Ok(key) = (self.key)(field);
      keys
        .insert(key)
        .then_some(())
        .ok_or(RecordError::Duplicate(field))?;

      self.check_entry(field, value.get(key))?;
    }

    Ok(())
  }

  fn read(&self, raw: &Assignments, _: &mut ()) -> Result<Assignments, Self::Error> {
    self.normalize(raw.to_owned())
  }

  fn write(&self, value: &Assignments, _: &mut ()) -> Result<Assignments, Self::Error> {
    Ok(value.to_owned())
  }
}
