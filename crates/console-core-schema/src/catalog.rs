//! A table with additional per-choice metadata such as labels or application
//! registrations. Decoding returns the original entry. Encoding checks the
//! whole record so a forged entry cannot borrow a registered key.

use super::{
  Domain, Effect, Equivalence, Identity, Never, Schema, Shape, Structural, Unknown, unique_by_key,
};
use alloc::{borrow::ToOwned, string::String};

#[derive(Clone, Copy)]
pub struct Catalog<T: 'static> {
  pub entries: &'static [T],
  pub key: fn(&T) -> &'static str,
  pub label: fn(&T) -> &'static str,
}

impl<T> Catalog<T> {
  pub fn entry(&self, encoded: &str) -> Result<Option<&'static T>, Never> {
    unique_by_key(self.entries, encoded, |row| (self.key)(row)).run(&mut ())
  }

  pub fn label_for(&self, encoded: &str) -> Result<Option<&'static str>, Never> {
    let Ok(found) = self.entry(encoded);
    Ok(found.map(self.label))
  }
}

impl<T: PartialEq> Schema for Catalog<T> {
  type Value = &'static T;
  type Description = &'static [T];
  type Encoded = str;
  type Requirements = ();
  type Error = Unknown;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.entries)
  }

  fn check(&self, value: &&'static T) -> Result<(), Unknown> {
    let Ok(found) = self.entry((self.key)(value));
    let entry = found.ok_or(Unknown::Value)?;
    let Ok(relation) = Identity::<&T>::SCHEMA.equivalent(&entry, value);

    match relation {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(Unknown::Value),
    }
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<&'static T, Unknown> {
    let Ok(found) = self.entry(encoded);
    found.ok_or(Unknown::Encoding)
  }

  fn write(&self, value: &&'static T, _: &mut ()) -> Result<String, Unknown> {
    Ok((self.key)(value).to_owned())
  }
}

impl<T: PartialEq> Structural for Catalog<T> {
  fn shape(&self) -> Result<Shape, Never> {
    let choices = self
      .entries
      .iter()
      .map(|row| (self.key)(row).to_owned())
      .collect();
    Ok(Shape::Scalar(Domain::Choices(choices)))
  }

  fn pretty(&self, value: &&'static T) -> Result<String, Unknown> {
    self.check(value)?;
    Ok((self.label)(value).to_owned())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Codec, InvalidShape};

  #[derive(Debug, PartialEq)]
  struct Entry {
    name: &'static str,
    id: u8,
  }

  const FIRST: Entry = Entry { name: "one", id: 1 };
  const CONFLICT: Entry = Entry { name: "one", id: 2 };

  const TABLE: Catalog<Entry> = Catalog {
    entries: &[FIRST],
    key: |item| item.name,
    label: |_| "One",
  };

  #[test]
  fn metadata_must_match_the_registered_record() {
    assert_eq!(TABLE.decode("one"), Ok(&FIRST));
    assert_eq!(TABLE.decode("two"), Err(Unknown::Encoding));
    assert_eq!(TABLE.encode(&&FIRST).as_deref(), Ok("one"));
    assert_eq!(TABLE.encode(&&CONFLICT), Err(Unknown::Value));
    assert_eq!(TABLE.pretty(&&FIRST).as_deref(), Ok("One"));
    assert_eq!(TABLE.pretty(&&CONFLICT), Err(Unknown::Value));
    assert_eq!(TABLE.label_for("one"), Ok(Some("One")));
    assert_eq!(TABLE.label_for("two"), Ok(None));
  }

  #[test]
  fn conflicting_keys_cannot_be_exported() {
    let table = Catalog {
      entries: &[FIRST, CONFLICT],
      ..TABLE
    };
    let Ok(shape) = table.shape();
    assert_eq!(shape.json_schema(), Err(InvalidShape::DuplicateChoice));
    assert_eq!(table.decode("one"), Err(Unknown::Encoding));
    assert_eq!(table.encode(&&FIRST), Err(Unknown::Value));
  }
}
